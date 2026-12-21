//! The appearance stage: with the geometry fixed, fit the surface (base
//! colour, roughness, normal tilt per corner), the medium (σ_t, g), the
//! diffuse share, the diffusion gain, a power per light and an exposure per
//! pose to images, by gradient descent.
//!
//! Each step takes one light, samples recorded rays from the training views
//! lit by it, and evaluates them in an rlx graph: surface reflection, single
//! scattering through the recorded segments, and the composite. rlx's
//! reverse mode gives the gradient of the L1 loss with respect to every
//! parameter in the graph, and with respect to each ray's diffusion term,
//! which comes in from outside: the diffusion fluence is a sparse solve
//! ([`crate::jade::diffusion`]), differentiated here by its adjoint — one
//! more solve, `K λ = ∂L/∂φ`, and then `∂L/∂θ = λ·(∂q/∂θ − ∂K/∂θ φ)` for σ_t,
//! g and every cell's albedo.

use rlx::{grad_with_loss, CompiledGraph, DType, Graph, GraphExt, NodeId, Session, Shape};
use rlx_optim::{Adam, Optimizer};

use crate::dataset::Dataset;
use crate::jade::diffusion::{cell_coef_with, inv_d, System};
use crate::jade::render::{HitRecord, LightState};
use crate::jade::{optics, tangent_frame, Jade, MAX_TILT};
use crate::vec::V3;

use super::rng::Rng;

#[derive(Clone, Debug)]
pub struct AppearanceConfig {
    pub rays_per_step: usize,
    /// Medium segments kept per ray (the nearest).
    pub max_segments: usize,
    /// Corners kept per wall.
    pub max_corners: usize,
    pub steps: usize,
    pub lr: f32,
    /// Weight of the penalty keeping normal tilts small.
    pub tilt_weight: f32,
    pub seed: u64,
    /// Print every this many steps (0: never).
    pub log_every: usize,
    /// Fit one grey power per light instead of one per channel. An RGB gain
    /// per light trades freely against the base colour's chroma (every light
    /// could carry the cast), so with lights known to be white this is what
    /// makes the base colour identifiable.
    pub grey_lights: bool,
    /// Where the rlx graph runs. The diffusion solves stay on the CPU.
    pub device: rlx::Device,
    /// Map base colours to albedo by this model's own thick-slab reflectance
    /// ([`crate::jade::optics::AlbedoMap::self_calibrated`]) rather than the
    /// random walk's constants. Off by default: on the path-traced soap it
    /// recovered σ_t worse (mean |log error| 0.137 against 0.091) at the same
    /// held-out PSNR, and the random walk's constants keep base colours
    /// meaning the same in JADE and in the path tracer it exports to.
    pub self_calibrated_albedo: bool,
    /// Hold the diffuse share at this value instead of fitting it (0: all the
    /// light below the surface goes through the medium).
    pub fixed_diffuse_share: Option<f64>,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        AppearanceConfig {
            rays_per_step: 1024,
            max_segments: 48,
            max_corners: 16,
            steps: 600,
            lr: 0.03,
            tilt_weight: 1e-3,
            seed: 1,
            log_every: 50,
            grey_lights: true,
            device: rlx::Device::Cpu,
            self_calibrated_albedo: false,
            fixed_diffuse_share: None,
        }
    }
}

/// A recorded training ray.
struct Sample {
    view: usize,
    rec: HitRecord,
    target: [f32; 3],
}

/// The fitted parameters in their unconstrained form, as the graph sees them.
#[derive(Clone)]
pub struct Params {
    pub base_logit: Vec<f32>,
    pub rough_logit: Vec<f32>,
    pub tilt: Vec<f32>,
    pub log_sigma_t: [f32; 3],
    pub g_raw: f32,
    pub s_logit: f32,
    pub log_gamma: f32,
    pub log_power: Vec<f32>,
    pub log_exposure: Vec<f32>,
}

const G_MAX: f64 = 0.9;
const NAMES: [&str; 9] = [
    "base_logit",
    "rough_logit",
    "tilt",
    "log_sigma_t",
    "g_raw",
    "s_logit",
    "log_gamma",
    "log_power",
    "log_exposure",
];

fn logit(x: f64) -> f64 {
    let x = x.clamp(1e-4, 1.0 - 1e-4);
    (x / (1.0 - x)).ln()
}
fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

impl Params {
    pub fn from_jade(j: &Jade, n_lights: usize, n_poses: usize) -> Params {
        Params {
            base_logit: j
                .surface
                .base_color
                .iter()
                .flat_map(|c| c.map(|v| logit(v) as f32))
                .collect(),
            rough_logit: j
                .surface
                .rough_logits
                .iter()
                .flat_map(|c| c.map(|v| v as f32))
                .collect(),
            tilt: j
                .surface
                .tilt
                .iter()
                .flat_map(|c| c.map(|v| v as f32))
                .collect(),
            log_sigma_t: j.medium.sigma_t.map(|v| v.ln() as f32),
            g_raw: (j.medium.g / G_MAX).clamp(-0.999, 0.999).atanh() as f32,
            s_logit: logit(j.diffuse_share) as f32,
            log_gamma: j.gamma.ln() as f32,
            log_power: vec![0.0; n_lights * 3],
            log_exposure: vec![0.0; n_poses],
        }
    }

    /// Write the constrained values back into the model.
    pub fn apply(&self, j: &mut Jade) {
        for (c, b) in j.surface.base_color.iter_mut().enumerate() {
            *b = [0, 1, 2].map(|k| sigmoid(self.base_logit[c * 3 + k] as f64));
        }
        for (c, r) in j.surface.rough_logits.iter_mut().enumerate() {
            *r = [0, 1, 2, 3].map(|k| self.rough_logit[c * 4 + k] as f64);
        }
        for (c, t) in j.surface.tilt.iter_mut().enumerate() {
            *t = [0, 1].map(|k| self.tilt[c * 2 + k] as f64);
        }
        j.medium.sigma_t = self.log_sigma_t.map(|v| (v as f64).exp());
        j.medium.g = G_MAX * (self.g_raw as f64).tanh();
        j.diffuse_share = sigmoid(self.s_logit as f64);
        j.gamma = (self.log_gamma as f64).exp();
    }

    fn slices(&mut self) -> [&mut [f32]; 9] {
        [
            &mut self.base_logit,
            &mut self.rough_logit,
            &mut self.tilt,
            &mut self.log_sigma_t,
            std::slice::from_mut(&mut self.g_raw),
            std::slice::from_mut(&mut self.s_logit),
            std::slice::from_mut(&mut self.log_gamma),
            &mut self.log_power,
            &mut self.log_exposure,
        ]
    }
}

/// Shapes the graph is compiled for.
#[derive(Clone, Copy)]
struct Dims {
    r: usize,
    k: usize,
    kc: usize,
    c: usize,
    uw: usize,
    l: usize,
    v: usize,
}

/// Build the per-batch loss graph. Returns it with the parameter nodes in
/// [`NAMES`] order followed by the `dterm` pseudo-parameter.
fn build_graph(d: Dims, tilt_weight: f32) -> (Graph, Vec<NodeId>) {
    let Dims {
        r,
        k,
        kc,
        c,
        uw,
        l,
        v,
    } = d;
    let f = DType::F32;
    let mut g = Graph::new("jade_appearance");
    let sh = |d: &[usize]| Shape::new(d, DType::F32);
    let base_logit = g.param("base_logit", sh(&[c, 3]));
    let rough_logit = g.param("rough_logit", sh(&[c, 4]));
    let tilt = g.param("tilt", sh(&[c, 2]));
    let log_st = g.param("log_sigma_t", sh(&[1, 3]));
    let g_raw = g.param("g_raw", sh(&[1, 1]));
    let s_logit = g.param("s_logit", sh(&[1, 1]));
    let log_gamma = g.param("log_gamma", sh(&[1, 1]));
    let log_power = g.param("log_power", sh(&[l, 3]));
    let log_exp = g.param("log_exposure", sh(&[v, 1]));
    let dterm = g.param("dterm", sh(&[r, 3]));

    let n0 = g.input("n0", sh(&[c, 3]));
    let t1 = g.input("t1", sh(&[c, 3]));
    let t2 = g.input("t2", sh(&[c, 3]));
    let corner_idx = g.input("corner_idx", sh(&[r * kc]));
    let corner_w = g.input("corner_w", sh(&[r, kc, 1]));
    let lv = g.input("l", sh(&[r, 3]));
    let vv = g.input("v", sh(&[r, 3]));
    let front = g.input("front", sh(&[r, 1]));
    let fres_vh = g.input("fres_vh", sh(&[r, 1]));
    let e_light = g.input("e_light", sh(&[r, 3]));
    let shadow_len = g.input("shadow_len", sh(&[r, 1]));
    let shadow_trans = g.input("shadow_trans", sh(&[r, 1]));
    let seg_base = g.input("seg_base", sh(&[r, k, 1]));
    let seg_rd = g.input("seg_rd", sh(&[r, k, 1]));
    let seg_fte = g.input("seg_fte", sh(&[r, k, 3]));
    let seg_cos = g.input("seg_cos", sh(&[r, k, 1]));
    let seg_wall = g.input("seg_wall", sh(&[r * k]));
    let wall_corner_idx = g.input("wall_corner_idx", sh(&[uw * kc]));
    let wall_corner_w = g.input("wall_corner_w", sh(&[uw, kc, 1]));
    let light_idx = g.input("light_idx", sh(&[r]));
    let pose_idx = g.input("pose_idx", sh(&[r]));
    let target = g.input("target", sh(&[r, 3]));
    let valid = g.input("valid", sh(&[r, 1]));

    let one = g.constant(1.0, f);
    let cst = |g: &mut Graph, x: f64| g.constant(x, f);
    let dot3 = |g: &mut Graph, a: NodeId, b: NodeId| {
        let m = g.mul(a, b);
        g.sum(m, vec![1], true)
    };
    let normalize = |g: &mut Graph, a: NodeId| {
        let d = dot3(g, a, a);
        let eps = g.constant(1e-12, f);
        let d = g.add(d, eps);
        let inv = g.rsqrt(d);
        g.mul(a, inv)
    };

    // Per-corner attributes.
    let base = g.sigmoid(base_logit);
    let rw = g.sm(rough_logit, 1);
    let lev = g.input("levels", sh(&[4, 1]));
    let rough_c = g.mm(rw, lev);
    let th = g.tanh(tilt);
    let mt = cst(&mut g, MAX_TILT);
    let th = g.mul(th, mt);
    let a0 = g.narrow_(th, 1, 0, 1);
    let a1 = g.narrow_(th, 1, 1, 1);
    let ta = g.mul(t1, a0);
    let tb = g.mul(t2, a1);
    let nc = g.add(n0, ta);
    let nc = g.add(nc, tb);
    let nc = normalize(&mut g, nc);

    // Blend at the hit.
    let blend = |g: &mut Graph, table: NodeId, width: usize| {
        let x = g.gather_(table, corner_idx, 0);
        let x = g.reshape_(x, vec![r as i64, kc as i64, width as i64]);
        let x = g.mul(x, corner_w);
        g.sum(x, vec![1], false)
    };
    let base_r = blend(&mut g, base, 3);
    let rough_r = blend(&mut g, rough_c, 1);
    let n = blend(&mut g, nc, 3);
    let n = normalize(&mut g, n);

    // Specular: GGX, Smith height-correlated, Schlick (precomputed from v·h).
    let nl = dot3(&mut g, n, lv);
    let nl = g.clamp_(nl, 1e-4, 1.0);
    let nv = dot3(&mut g, n, vv);
    let nv = g.clamp_(nv, 1e-4, 1.0);
    let hsum = g.add(lv, vv);
    let h = normalize(&mut g, hsum);
    let nh = dot3(&mut g, n, h);
    let rr = g.clamp_(rough_r, 0.01, 1.0);
    let alpha = g.mul(rr, rr);
    let a2 = g.mul(alpha, alpha);
    let a2m1 = g.sub(a2, one);
    let nh2 = g.mul(nh, nh);
    let den = g.mul(nh2, a2m1);
    let den = g.add(den, one);
    let den2 = g.mul(den, den);
    let pi = cst(&mut g, std::f64::consts::PI);
    let den2 = g.mul(den2, pi);
    let dd = g.div(a2, den2);
    let one_m_a2 = g.sub(one, a2);
    let smith = |g: &mut Graph, x: NodeId| {
        let x2 = g.mul(x, x);
        let t = g.mul(x2, one_m_a2);
        let t = g.add(t, a2);
        g.sqrt(t)
    };
    let sv = smith(&mut g, nv);
    let sl = smith(&mut g, nl);
    let gv = g.mul(nl, sv);
    let gl = g.mul(nv, sl);
    let gs = g.add(gv, gl);
    let half = cst(&mut g, 0.5);
    let vis = g.div(half, gs);
    let spec = g.mul(dd, vis);
    let spec = g.mul(spec, fres_vh);
    let spec = g.mul(spec, nl);
    let spec = g.mul(spec, front);
    let inv_pi = cst(&mut g, 1.0 / std::f64::consts::PI);
    let lam = g.mul(base_r, nl);
    let lam = g.mul(lam, inv_pi);
    let lam = g.mul(lam, front);

    // Light reaching the hit, through any medium in between.
    let st = g.exp(log_st);
    let sl_st = g.mul(shadow_len, st);
    let sl_st = g.neg(sl_st);
    let att = g.exp(sl_st);
    let att = g.mul(att, shadow_trans);
    let e_s = g.mul(e_light, att);

    // Single scattering. Albedo per wall from its corners' base colours
    // (Chiang et al.'s inversion), gathered per segment.
    let wc = g.gather_(base, wall_corner_idx, 0);
    let wc = g.reshape_(wc, vec![uw as i64, kc as i64, 3]);
    let wc = g.mul(wc, wall_corner_w);
    let wc = g.sum(wc, vec![1], false);
    let wc = g.clamp_(wc, 0.0, 0.999);
    let amap = g.input("amap", sh(&[5]));
    let c0 = g.narrow_(amap, 0, 0, 1);
    let c1 = g.narrow_(amap, 0, 1, 1);
    let q0 = g.narrow_(amap, 0, 2, 1);
    let q1 = g.narrow_(amap, 0, 3, 1);
    let q2 = g.narrow_(amap, 0, 4, 1);
    let wc2 = g.mul(wc, wc);
    let t_q1 = g.mul(wc, q1);
    let t_q2 = g.mul(wc2, q2);
    let rad = g.add(q0, t_q1);
    let rad = g.add(rad, t_q2);
    let rad = g.sqrt(rad);
    let lin = g.mul(wc, c1);
    let lin = g.add(c0, lin);
    let sv_ = g.sub(lin, rad);
    let sv2 = g.mul(sv_, sv_);
    let albedo = g.sub(one, sv2);
    let a_seg = g.gather_(albedo, seg_wall, 0);
    let a_seg = g.reshape_(a_seg, vec![r as i64, k as i64, 3]);

    let gg = g.tanh(g_raw);
    let gmax = cst(&mut g, G_MAX);
    let gg = g.mul(gg, gmax);
    let g2 = g.mul(gg, gg);
    let num = g.sub(one, g2);
    let two = cst(&mut g, 2.0);
    let gcos = g.mul(seg_cos, gg);
    let gcos = g.mul(gcos, two);
    let hd = g.add(one, g2);
    let hd = g.sub(hd, gcos);
    let hd15 = g.sqrt(hd);
    let hd15 = g.mul(hd15, hd);
    let four_pi = cst(&mut g, 4.0 * std::f64::consts::PI);
    let hd15 = g.mul(hd15, four_pi);
    let phase = g.div(num, hd15);

    // ∫ σ_t e^{−σ_t(base + rate s)} ds over δ = e^{−σ_t base}(1 − e^{−σ_t rate δ})/rate.
    // `seg_rd` is rate·δ, `seg_fte` the camera Fresnel times irradiance
    // divided by rate (rate floored on the CPU side).
    let st3 = g.reshape_(st, vec![1, 1, 3]);
    let eb = g.mul(seg_base, st3);
    let eb = g.neg(eb);
    let eb = g.exp(eb);
    let er = g.mul(seg_rd, st3);
    let er = g.neg(er);
    let er = g.exp(er);
    let frac = g.sub(one, er);
    let w = g.mul(eb, frac);
    let w = g.mul(w, seg_fte);
    let w = g.mul(w, a_seg);
    let w = g.mul(w, phase);
    let single = g.sum(w, vec![1], false);

    let gamma = g.exp(log_gamma);
    let diff = g.mul(dterm, gamma);

    let s = g.sigmoid(s_logit);
    let oms = g.sub(one, s);
    let surf = g.mul(lam, s);
    let surf = g.add(spec, surf);
    let surf = g.mul(surf, e_s);
    let vol = g.add(single, diff);
    let vol = g.mul(vol, oms);
    let phys = g.add(surf, vol);

    let lp = g.gather_(log_power, light_idx, 0);
    let le = g.gather_(log_exp, pose_idx, 0);
    let gain = g.add(lp, le);
    let gain = g.exp(gain);
    let pred = g.mul(phys, gain);

    let err = g.sub(pred, target);
    let err2 = g.mul(err, err);
    let ceps = cst(&mut g, 1e-6);
    let err2 = g.add(err2, ceps);
    let ab = g.sqrt(err2);
    let ab = g.mul(ab, valid);
    let nvalid = g.sum(valid, vec![0, 1], false);
    let nvalid = g.add(nvalid, one);
    let lsum = g.sum(ab, vec![0, 1], false);
    let loss = g.div(lsum, nvalid);
    let tsq = g.mul(tilt, tilt);
    let tsum = g.sum(tsq, vec![0, 1], false);
    let tw = cst(&mut g, tilt_weight as f64 / c as f64);
    let treg = g.mul(tsum, tw);
    let loss = g.add(loss, treg);
    g.set_outputs(vec![loss]);
    (
        g,
        vec![
            base_logit,
            rough_logit,
            tilt,
            log_st,
            g_raw,
            s_logit,
            log_gamma,
            log_power,
            log_exp,
            dterm,
        ],
    )
}

pub struct AppearanceTrainer<'a> {
    pub jade: Jade,
    pub params: Params,
    data: &'a Dataset,
    /// Training views per light index.
    by_light: Vec<Vec<usize>>,
    lights: Vec<LightState>,
    samples: Vec<Vec<Sample>>,
    dims: Dims,
    compiled: CompiledGraph,
    opt: Adam,
    cfg: AppearanceConfig,
    rng: Rng,
    pub history: Vec<f32>,
}

impl<'a> AppearanceTrainer<'a> {
    /// `train_views` are indices into `data.views`. Light indices and poses
    /// are taken from the views.
    pub fn new(
        mut jade: Jade,
        data: &'a Dataset,
        train_views: &[usize],
        cfg: AppearanceConfig,
    ) -> AppearanceTrainer<'a> {
        assert_eq!(
            jade.multiple_scattering,
            crate::jade::MultipleScattering::VolumeDiffusion,
            "the trainer differentiates the volume diffusion; switch to the dipole after fitting"
        );
        if let Some(share) = cfg.fixed_diffuse_share {
            jade.diffuse_share = share.clamp(1e-4, 1.0 - 1e-4);
        }
        if cfg.self_calibrated_albedo {
            jade.albedo_map =
                optics::AlbedoMap::self_calibrated(jade.medium.eta, jade.diffusion_model);
        }
        let n_lights = data.views.iter().map(|v| v.light_index).max().unwrap_or(0) + 1;
        let n_poses = data.views.iter().map(|v| v.pose).max().unwrap_or(0) + 1;
        let mut by_light = vec![Vec::new(); n_lights];
        for &v in train_views {
            by_light[data.views[v].light_index].push(v);
        }
        // Per-light paths: geometry only, computed once.
        let mut lights = Vec::with_capacity(n_lights);
        for li in 0..n_lights {
            let light = data
                .views
                .iter()
                .find(|v| v.light_index == li)
                .map(|v| v.light)
                .unwrap();
            lights.push(jade.light_paths(light));
        }
        // Record every masked pixel of every training view.
        let mut samples: Vec<Vec<Sample>> = (0..n_lights).map(|_| Vec::new()).collect();
        for (li, views) in by_light.iter().enumerate() {
            for &vi in views {
                let view = &data.views[vi];
                let cam = &view.camera;
                let start = jade.foam.locate(cam.position, 0);
                let (w, h) = (cam.width as usize, cam.height as usize);
                let rec = |i: usize| -> Option<Sample> {
                    let (x, y) = (i % w, i / w);
                    let px = view.pixel(x, y);
                    if px[3] < 0.5 {
                        return None;
                    }
                    let d = cam.ray(x as f64 + 0.5, y as f64 + 0.5);
                    let rec = jade.record(&lights[li], start, cam.position, d, 1e30)?;
                    Some(Sample {
                        view: vi,
                        rec,
                        target: [px[0], px[1], px[2]],
                    })
                };
                #[cfg(feature = "parallel")]
                let got: Vec<Sample> = {
                    use rayon::prelude::*;
                    (0..w * h).into_par_iter().filter_map(rec).collect()
                };
                #[cfg(not(feature = "parallel"))]
                let got: Vec<Sample> = (0..w * h).filter_map(rec).collect();
                samples[li].extend(got);
            }
        }
        let dims = Dims {
            r: cfg.rays_per_step,
            k: cfg.max_segments,
            kc: cfg.max_corners,
            c: jade.surface.position.len(),
            uw: (cfg.rays_per_step * cfg.max_segments).min(jade.walls.len()),
            l: n_lights,
            v: n_poses,
        };
        let (graph, nodes) = build_graph(dims, cfg.tilt_weight);
        let backward = grad_with_loss(&graph, &nodes);
        let compiled = Session::new(cfg.device).compile(backward);
        let params = Params::from_jade(&jade, n_lights, n_poses);
        let rng = Rng::new(cfg.seed);
        let opt = Adam::new(cfg.lr);
        AppearanceTrainer {
            jade,
            params,
            data,
            by_light,
            lights,
            samples,
            dims,
            compiled,
            opt,
            cfg,
            rng,
            history: Vec::new(),
        }
    }

    /// Mean fitted base colour over the corners some training ray blends —
    /// the ones the images say anything about. Corners nothing sees keep
    /// their starting colour, and a plain mean over all of them reports that.
    pub fn mean_seen_base_color(&self) -> [f64; 3] {
        let mut seen = vec![false; self.jade.surface.position.len()];
        for pool in &self.samples {
            for s in pool {
                for &c in &s.rec.corners {
                    seen[c as usize] = true;
                }
            }
        }
        let mut acc = [0.0f64; 3];
        let mut n = 0.0f64;
        for (c, b) in self.jade.surface.base_color.iter().enumerate() {
            if seen[c] {
                for k in 0..3 {
                    acc[k] += b[k];
                }
                n += 1.0;
            }
        }
        acc.map(|v| v / n.max(1.0))
    }

    /// The device the compiled graph runs on (after any fallback).
    pub fn device(&self) -> rlx::Device {
        self.compiled.device()
    }

    /// Recorded rays available for light `li`.
    pub fn samples_for(&self, li: usize) -> usize {
        self.samples[li].len()
    }

    pub fn num_samples(&self) -> usize {
        self.samples.iter().map(|s| s.len()).sum()
    }

    /// Run the configured number of steps.
    pub fn train(&mut self) {
        for step in 0..self.cfg.steps {
            // Cosine decay to a tenth of the rate: the batches differ in
            // light and pose, and a constant rate keeps the medium wandering.
            let f = 0.5
                * (1.0 + (std::f32::consts::PI * step as f32 / self.cfg.steps.max(1) as f32).cos());
            self.opt.set_lr(self.cfg.lr * (0.1 + 0.9 * f));
            let loss = self.step();
            if self.cfg.log_every > 0
                && (step % self.cfg.log_every == 0 || step + 1 == self.cfg.steps)
            {
                let m = &self.jade.medium;
                println!(
                    "appearance {step:5}: loss {loss:.5}  σt [{:.2} {:.2} {:.2}]  g {:.3}  s {:.3}  γ {:.3}",
                    m.sigma_t[0], m.sigma_t[1], m.sigma_t[2], m.g, self.jade.diffuse_share, self.jade.gamma
                );
            }
        }
    }

    /// One step on one light. Returns the loss.
    pub fn step(&mut self) -> f32 {
        let lights_with_data: Vec<usize> = (0..self.samples.len())
            .filter(|&l| !self.samples[l].is_empty())
            .collect();
        let li = lights_with_data[self.rng.below(lights_with_data.len())];
        let n = self.samples[li].len();
        let picks: Vec<usize> = (0..self.dims.r).map(|_| self.rng.below(n)).collect();
        let (loss, grads) = self.loss_and_grad(li, &picks, 1e-6);
        let c = self.dims.c;
        let shapes: [Vec<usize>; 9] = [
            vec![c, 3],
            vec![c, 4],
            vec![c, 2],
            vec![1, 3],
            vec![1, 1],
            vec![1, 1],
            vec![1, 1],
            vec![self.dims.l, 3],
            vec![self.dims.v, 1],
        ];
        {
            let vals = self.params.slices();
            for (q, v) in vals.into_iter().enumerate() {
                let gq = &grads[q];
                if gq.iter().all(|x| x.is_finite()) {
                    self.opt.step(NAMES[q], &shapes[q], v, gq);
                }
            }
        }
        self.opt.end_iteration();
        self.params.apply(&mut self.jade);
        self.history.push(loss);
        loss
    }

    /// Loss and gradient (in [`NAMES`] order) on rays `picks` of light `li`
    /// under the current parameters, diffusion solved to `tol`.
    pub fn loss_and_grad(&mut self, li: usize, picks: &[usize], tol: f64) -> (f32, Vec<Vec<f32>>) {
        let Dims { k, kc, c, uw, .. } = self.dims;
        self.params.apply(&mut self.jade);
        let mut ls = std::mem::replace(&mut self.lights[li], LightState::placeholder());
        let t_solve = std::time::Instant::now();
        self.jade.solve_light(&mut ls, tol);
        let t_solve = t_solve.elapsed();
        let t_batch = std::time::Instant::now();

        // Gather the batch.
        let pool = &self.samples[li];
        let j = &self.jade;
        let mut b = Batch::new(self.dims);
        let mut wall_slot: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        let eta = j.medium.eta;
        for (ri, &pi) in picks.iter().enumerate() {
            let s = &pool[pi];
            let rec = &s.rec;
            let view = &self.data.views[s.view];
            b.light_idx[ri] = view.light_index as f32;
            b.pose_idx[ri] = view.pose as f32;
            b.target[ri * 3..ri * 3 + 3].copy_from_slice(&s.target);
            b.valid[ri] = 1.0;
            let ncorner = rec.corners.len().min(kc);
            let wsum: f64 = rec.weights[..ncorner].iter().sum();
            let mut dt = [0.0; 3];
            for q in 0..ncorner {
                let cid = rec.corners[q];
                let wq = rec.weights[q] / wsum;
                b.corner_idx[ri * kc + q] = cid as f32;
                b.corner_w[ri * kc + q] = wq as f32;
                for ch in 0..3 {
                    dt[ch] += wq * ls.corner_exitance[cid as usize][ch];
                }
            }
            let scale = rec.ft_cam / std::f64::consts::PI;
            for ch in 0..3 {
                b.dterm[ri * 3 + ch] = (scale * dt[ch]) as f32;
                b.e_light[ri * 3 + ch] = (ls.light.intensity[ch] / rec.d2) as f32;
            }
            b.l[ri * 3..ri * 3 + 3].copy_from_slice(&rec.l.to_f32());
            b.v[ri * 3..ri * 3 + 3].copy_from_slice(&rec.v.to_f32());
            let mut ns = V3::ZERO;
            for q in 0..rec.corners.len() {
                ns += j.surface.base_normal[rec.corners[q] as usize] * rec.weights[q];
            }
            b.front[ri] = if ns.dot(rec.l) > 0.0 && ns.dot(rec.v) > 0.0 {
                1.0
            } else {
                0.0
            };
            let hv = (rec.l + rec.v).normalize();
            b.fres_vh[ri] = optics::fresnel_schlick(rec.v.dot(hv), eta) as f32;
            b.shadow_len[ri] = rec.shadow_len as f32;
            b.shadow_trans[ri] = rec.shadow_trans as f32;
            for (si, seg) in rec.segments.iter().take(k).enumerate() {
                let o = ri * k + si;
                let w = j.cell_wall[seg.cell as usize];
                let slot = match wall_slot.get(&w) {
                    Some(&s) => s,
                    None => {
                        let s = wall_slot.len();
                        if s >= uw {
                            continue;
                        }
                        wall_slot.insert(w, s);
                        let cs = j.corners_of(w);
                        let nn = cs.len().min(kc);
                        for q in 0..nn {
                            b.wall_corner_idx[s * kc + q] = cs[q] as f32;
                            b.wall_corner_w[s * kc + q] = 1.0 / nn as f32;
                        }
                        s
                    }
                };
                let rate = seg.rate.max(1e-4);
                b.seg_base[o] = seg.base as f32;
                b.seg_rd[o] = (rate * seg.delta) as f32;
                for ch in 0..3 {
                    b.seg_fte[o * 3 + ch] = (seg.ft * seg.e[ch] / rate) as f32;
                }
                b.seg_cos[o] = seg.cos as f32;
                b.seg_wall[o] = slot as f32;
            }
        }
        // Constants per corner.
        let mut n0 = vec![0f32; c * 3];
        let mut t1 = vec![0f32; c * 3];
        let mut t2 = vec![0f32; c * 3];
        for q in 0..c {
            let n = j.surface.base_normal[q];
            let (a, bb) = tangent_frame(n);
            n0[q * 3..q * 3 + 3].copy_from_slice(&n.to_f32());
            t1[q * 3..q * 3 + 3].copy_from_slice(&a.to_f32());
            t2[q * 3..q * 3 + 3].copy_from_slice(&bb.to_f32());
        }
        let levels = j.surface.rough_levels.map(|v| v as f32);
        let amap = j.albedo_map.p.map(|v| v as f32);

        // Run.
        {
            let p = &mut self.params;
            let vals: [&mut [f32]; 9] = p.slices();
            for (name, v) in NAMES.iter().zip(vals) {
                self.compiled.set_param(name, v);
            }
        }
        self.compiled.set_param("dterm", &b.dterm);
        let t_batch = t_batch.elapsed();
        let t_run = std::time::Instant::now();
        let out = self.compiled.run(&[
            ("n0", &n0),
            ("t1", &t1),
            ("t2", &t2),
            ("levels", &levels),
            ("amap", &amap),
            ("corner_idx", &b.corner_idx),
            ("corner_w", &b.corner_w),
            ("l", &b.l),
            ("v", &b.v),
            ("front", &b.front),
            ("fres_vh", &b.fres_vh),
            ("e_light", &b.e_light),
            ("shadow_len", &b.shadow_len),
            ("shadow_trans", &b.shadow_trans),
            ("seg_base", &b.seg_base),
            ("seg_rd", &b.seg_rd),
            ("seg_fte", &b.seg_fte),
            ("seg_cos", &b.seg_cos),
            ("seg_wall", &b.seg_wall),
            ("wall_corner_idx", &b.wall_corner_idx),
            ("wall_corner_w", &b.wall_corner_w),
            ("light_idx", &b.light_idx),
            ("pose_idx", &b.pose_idx),
            ("target", &b.target),
            ("valid", &b.valid),
            ("d_output", &[1.0]),
        ]);
        // [loss, ∂loss/∂node for each requested node, in order].
        let loss = out[0][0];
        let mut grads: Vec<Vec<f32>> = out[1..].to_vec();

        // The diffusion term's gradient, through the solve.
        let d_dterm = grads.pop().unwrap();
        let t_run = t_run.elapsed();
        let t_adj = std::time::Instant::now();
        let mut extra = self.diffusion_gradient(&ls, picks, li, &d_dterm);
        for ch in 0..3 {
            if !extra.adjoint[ch].is_empty() {
                ls.adjoint[ch] = std::mem::take(&mut extra.adjoint[ch]);
            }
        }
        if std::env::var("JADE_PROFILE").is_ok() {
            eprintln!(
                "step: solve {t_solve:.0?} ({} CG its), batch {t_batch:.0?}, graph {t_run:.0?}, adjoint {:.0?}",
                ls.cg_iterations,
                t_adj.elapsed()
            );
        }
        for (q, gq) in extra.base_logit.iter().enumerate() {
            grads[0][q] += *gq as f32;
        }
        for ch in 0..3 {
            grads[3][ch] += extra.log_sigma_t[ch] as f32;
        }
        grads[4][0] += extra.g_raw as f32;
        // Exposure of pose 0 is the gauge: power and exposure trade freely.
        grads[8][0] = 0.0;
        if self.cfg.fixed_diffuse_share.is_some() {
            grads[5][0] = 0.0;
        }
        if self.cfg.grey_lights {
            for l in grads[7].chunks_mut(3) {
                let m = (l[0] + l[1] + l[2]) / 3.0;
                l.iter_mut().for_each(|v| *v = m);
            }
        }
        self.lights[li] = ls;
        (loss, grads)
    }

    /// Gradient of the loss with respect to σ_t, g and the base colours that
    /// reaches them through the diffusion fluence, given `∂L/∂dterm` for
    /// the batch. Adjoint method, per channel.
    fn diffusion_gradient(
        &self,
        ls: &LightState,
        picks: &[usize],
        li: usize,
        d_dterm: &[f32],
    ) -> ExtraGrad {
        let j = &self.jade;
        let gamma = j.gamma;
        let kc = self.dims.kc;
        let nc = j.surface.position.len();
        // ∂L/∂M_corner, then ∂L/∂M_wall (area-weighted corner means).
        let mut d_corner = vec![[0.0f64; 3]; nc];
        for (ri, &pi) in picks.iter().enumerate() {
            let rec = &self.samples[li][pi].rec;
            let ncorner = rec.corners.len().min(kc);
            let wsum: f64 = rec.weights[..ncorner].iter().sum();
            let scale = rec.ft_cam / std::f64::consts::PI * gamma;
            for q in 0..ncorner {
                let wq = rec.weights[q] / wsum;
                for ch in 0..3 {
                    d_corner[rec.corners[q] as usize][ch] +=
                        d_dterm[ri * 3 + ch] as f64 / gamma * scale * wq;
                }
            }
        }
        let mut corner_area = vec![0.0; nc];
        for (w, wall) in j.walls.iter().enumerate() {
            for &cid in j.corners_of(w as u32) {
                corner_area[cid as usize] += wall.area;
            }
        }
        let mut out = ExtraGrad {
            adjoint: [Vec::new(), Vec::new(), Vec::new()],
            base_logit: vec![0.0; nc * 3],
            log_sigma_t: [0.0; 3],
            g_raw: 0.0,
        };
        let g = j.medium.g;
        let a_bc = optics::diffuse_fresnel_a(j.medium.eta);
        // One channel's adjoint: (∂L/∂log σ_t, ∂L/∂g, ∂L/∂albedo per cell).
        let channel = |ch: usize| -> (f64, f64, Vec<(u32, f64)>, Vec<f64>) {
            let mut d_g_total = 0.0;
            let mut d_alb: Vec<(u32, f64)> = Vec::new();
            let sys: &System = &ls.systems[ch];
            let phi = &ls.phi[ch];
            let mut d_phi = vec![0.0; sys.len()];
            let mut d_gw = vec![0.0; j.walls.len()];
            for (w, wall) in j.walls.iter().enumerate() {
                let mut dm = 0.0;
                for &cid in j.corners_of(w as u32) {
                    let ca = corner_area[cid as usize];
                    if ca > 0.0 {
                        dm += d_corner[cid as usize][ch] * wall.area / ca;
                    }
                }
                if dm == 0.0 {
                    continue;
                }
                let row = sys.row_of[wall.inner as usize] as usize;
                d_phi[row] += sys.wall_g[w] * dm;
                d_gw[w] += phi[row] * dm;
            }
            if d_phi.iter().all(|v| *v == 0.0) && d_gw.iter().all(|v| *v == 0.0) {
                return (0.0, 0.0, d_alb, Vec::new());
            }
            let warm = (ls.adjoint[ch].len() == sys.len()).then(|| ls.adjoint[ch].clone());
            let (lambda, _) = sys.solve_from(&d_phi, warm, 1e-6, 4000);
            let st = j.medium.sigma_t[ch];
            // ∂L/∂(1/D_i), ∂L/∂σ_a,i, ∂L/∂q_i per row.
            let n = sys.len();
            let mut d_r = vec![0.0; n];
            let mut d_sa = vec![0.0; n];
            let coef: Vec<_> = sys
                .cells
                .iter()
                .map(|&cell| cell_coef_with(j.diffusion_model, st, j.albedo(cell)[ch], g))
                .collect();
            let rinv: Vec<f64> = coef.iter().map(|c| 1.0 / c.d).collect();
            for (row, &cell) in sys.cells.iter().enumerate() {
                let i = cell as usize;
                let pi = j.foam.sites[i];
                let s = j.foam.adj_ptr[i] as usize;
                for (kk, &nb) in j.foam.neighbors(cell).iter().enumerate() {
                    let area = j.geom.face_area[s + kk];
                    if area <= 0.0 {
                        continue;
                    }
                    let hh = 0.5 * (j.foam.sites[nb as usize] - pi).length();
                    let rn = sys.row_of[nb as usize];
                    if rn != u32::MAX {
                        let rn = rn as usize;
                        // Each face is visited from both sides; take half.
                        let cij = area / (hh * (rinv[row] + rinv[rn]));
                        let dk = -(lambda[row] - lambda[rn]) * (phi[row] - phi[rn]);
                        let dc_dri = -cij / (rinv[row] + rinv[rn]);
                        d_r[row] += 0.5 * dk * dc_dri;
                        d_r[rn] += 0.5 * dk * dc_dri;
                    } else {
                        let w = j.wall_of_edge[s + kk];
                        if w == u32::MAX {
                            continue;
                        }
                        let hb = crate::jade::diffusion::boundary_distance(j, w, pi, hh);
                        let gw = 1.0 / (2.0 * a_bc + hb * rinv[row]);
                        let dg_dr = -hb * gw * gw;
                        let ap = j.projected_area(w);
                        let dk = -lambda[row] * phi[row] * ap + d_gw[w as usize];
                        d_r[row] += dk * dg_dr;
                    }
                }
                d_sa[row] = -lambda[row] * phi[row] * j.geom.volume[i];
            }
            // Chain to σ_t, g and albedo through 1/D ([`inv_d`]), σ_a = σ_t(1 − a),
            // q = a σ_t (1 − g) V e S(σ_t), S the cell's mean attenuation.
            let mut d_st = 0.0;
            for (row, &cell) in sys.cells.iter().enumerate() {
                let i = cell as usize;
                let a = j.albedo(cell)[ch];
                let v = j.geom.volume[i];
                let (sa, dsa) = j.cell_attenuation(ls, cell, st);
                let e = ls.e_geo[i][ch] * sa;
                let dq = lambda[row];
                let dq_dst = a * (1.0 - g) * v * ls.e_geo[i][ch] * (sa + st * dsa);
                let (_, dr_dst, dr_da, dr_dg) = inv_d(j.diffusion_model, st, a, g);
                d_st += d_r[row] * dr_dst + d_sa[row] * (1.0 - a) + dq * dq_dst;
                d_g_total += d_r[row] * dr_dg + dq * (-a * st * v * e);
                d_alb.push((
                    cell,
                    d_r[row] * dr_da - d_sa[row] * st + dq * st * (1.0 - g) * v * e,
                ));
            }
            (d_st * st, d_g_total, d_alb, lambda)
        };
        #[cfg(feature = "parallel")]
        let per: Vec<_> = {
            use rayon::prelude::*;
            (0..3).into_par_iter().map(channel).collect()
        };
        #[cfg(not(feature = "parallel"))]
        let per: Vec<_> = (0..3).map(channel).collect();
        let mut d_albedo_cell = vec![[0.0f64; 3]; j.foam.len()];
        let mut d_g_total = 0.0;
        for (ch, (dst, dg, da, lambda)) in per.into_iter().enumerate() {
            out.log_sigma_t[ch] = dst;
            if !lambda.is_empty() {
                out.adjoint[ch] = lambda;
            }
            d_g_total += dg;
            for (cell, v) in da {
                d_albedo_cell[cell as usize][ch] += v;
            }
        }
        out.g_raw = d_g_total * G_MAX * (1.0 - (j.medium.g / G_MAX).powi(2));
        // Albedo → wall colour → corner base colours.
        if j.albedo_override.is_none() {
            for (i, da) in d_albedo_cell.iter().enumerate() {
                if !j.inside[i] || da.iter().all(|v| *v == 0.0) {
                    continue;
                }
                let w = j.cell_wall[i];
                if w == u32::MAX {
                    continue;
                }
                let wc = j.wall_color(w);
                let cs = j.corners_of(w);
                let nn = cs.len().min(kc);
                for ch in 0..3 {
                    let dwc = da[ch] * j.albedo_map.deriv(wc[ch]);
                    for &cid in &cs[..nn] {
                        let b = j.surface.base_color[cid as usize][ch];
                        out.base_logit[cid as usize * 3 + ch] += dwc / nn as f64 * b * (1.0 - b);
                    }
                }
            }
        }
        out
    }

    /// Render one dataset view with the current parameters, including the
    /// fitted light power and exposure.
    pub fn render_view(&mut self, view: usize) -> Vec<[f32; 3]> {
        let v = &self.data.views[view];
        self.params.apply(&mut self.jade);
        let ls = self.jade.light(v.light);
        let (img, _) = self.jade.render(&ls, &v.camera);
        let gain = self.gain(v.light_index, v.pose);
        img.iter()
            .map(|c| [0, 1, 2].map(|k| c[k] * gain[k]))
            .collect()
    }

    pub fn gain(&self, light: usize, pose: usize) -> [f32; 3] {
        [0, 1, 2]
            .map(|k| (self.params.log_power[light * 3 + k] + self.params.log_exposure[pose]).exp())
    }

    /// Mean gain over lights (held-out lights have no fitted power of their
    /// own; the mean of the fitted ones stands in).
    pub fn mean_power(&self) -> [f32; 3] {
        let l = self.dims.l;
        let trained: Vec<usize> = (0..l).filter(|&x| !self.by_light[x].is_empty()).collect();
        [0, 1, 2].map(|k| {
            trained
                .iter()
                .map(|&x| self.params.log_power[x * 3 + k])
                .sum::<f32>()
                / trained.len().max(1) as f32
        })
    }

    pub fn into_jade(mut self) -> Jade {
        self.params.apply(&mut self.jade);
        self.jade
    }
}

struct ExtraGrad {
    adjoint: [Vec<f64>; 3],
    base_logit: Vec<f64>,
    log_sigma_t: [f64; 3],
    g_raw: f64,
}

struct Batch {
    corner_idx: Vec<f32>,
    corner_w: Vec<f32>,
    l: Vec<f32>,
    v: Vec<f32>,
    front: Vec<f32>,
    fres_vh: Vec<f32>,
    e_light: Vec<f32>,
    shadow_len: Vec<f32>,
    shadow_trans: Vec<f32>,
    seg_base: Vec<f32>,
    seg_rd: Vec<f32>,
    seg_fte: Vec<f32>,
    seg_cos: Vec<f32>,
    seg_wall: Vec<f32>,
    wall_corner_idx: Vec<f32>,
    wall_corner_w: Vec<f32>,
    light_idx: Vec<f32>,
    pose_idx: Vec<f32>,
    target: Vec<f32>,
    valid: Vec<f32>,
    dterm: Vec<f32>,
}

impl Batch {
    fn new(d: Dims) -> Batch {
        let Dims { r, k, kc, uw, .. } = d;
        Batch {
            corner_idx: vec![0.0; r * kc],
            corner_w: vec![0.0; r * kc],
            l: vec![0.0; r * 3],
            v: vec![0.0; r * 3],
            front: vec![0.0; r],
            fres_vh: vec![0.0; r],
            e_light: vec![0.0; r * 3],
            shadow_len: vec![0.0; r],
            shadow_trans: vec![0.0; r],
            seg_base: vec![0.0; r * k],
            seg_rd: vec![0.0; r * k],
            seg_fte: vec![0.0; r * k * 3],
            seg_cos: vec![0.0; r * k],
            seg_wall: vec![0.0; r * k],
            wall_corner_idx: vec![0.0; uw * kc],
            wall_corner_w: vec![0.0; uw * kc],
            light_idx: vec![0.0; r],
            pose_idx: vec![0.0; r],
            target: vec![0.0; r * 3],
            valid: vec![0.0; r],
            dterm: vec![0.0; r * 3],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::setup;
    use super::*;

    #[test]
    fn diffusion_adjoint_matches_finite_differences() {
        for model in [
            crate::jade::diffusion::DiffusionModel::Classical,
            crate::jade::diffusion::DiffusionModel::Grosjean,
        ] {
            adjoint_case(model);
        }
    }

    fn adjoint_case(model: crate::jade::diffusion::DiffusionModel) {
        let (mut j, data) = setup();
        j.diffusion_model = model;
        let train: Vec<usize> = (0..data.views.len()).collect();
        let cfg = AppearanceConfig {
            rays_per_step: 96,
            max_segments: 32,
            max_corners: 16,
            steps: 0,
            log_every: 0,
            ..Default::default()
        };
        let mut t = AppearanceTrainer::new(j, &data, &train, cfg);
        let li = 1;
        let n = t.samples_for(li);
        assert!(n > 50);
        let picks: Vec<usize> = (0..96).map(|i| (i * 7) % n).collect();
        let (_, grads) = t.loss_and_grad(li, &picks, 1e-12);
        let mut check =
            |name: &str, get: &dyn Fn(&mut Params) -> &mut f32, analytic: f32, h: f32| {
                let x0 = *get(&mut t.params);
                *get(&mut t.params) = x0 + h;
                let (lp, _) = t.loss_and_grad(li, &picks, 1e-12);
                *get(&mut t.params) = x0 - h;
                let (lm, _) = t.loss_and_grad(li, &picks, 1e-12);
                *get(&mut t.params) = x0;
                let fd = (lp - lm) / (2.0 * h);
                println!("{model:?} {name}: analytic {analytic:.6e} fd {fd:.6e}");
                assert!(
                    (fd - analytic).abs() <= 0.05 * fd.abs().max(analytic.abs()) + 1e-6,
                    "{name}: analytic {analytic} vs fd {fd}"
                );
            };
        check("log σt[0]", &|p| &mut p.log_sigma_t[0], grads[3][0], 1e-2);
        check("log σt[2]", &|p| &mut p.log_sigma_t[2], grads[3][2], 1e-2);
        check("g_raw", &|p| &mut p.g_raw, grads[4][0], 1e-2);
        check("log γ", &|p| &mut p.log_gamma, grads[6][0], 1e-2);
        // The base colour with the largest gradient: reaches the loss through
        // the surface, single scattering and the diffusion albedo at once.
        let q = (0..grads[0].len())
            .max_by(|&a, &b| grads[0][a].abs().partial_cmp(&grads[0][b].abs()).unwrap())
            .unwrap();
        check(
            "base logit",
            &move |p| &mut p.base_logit[q],
            grads[0][q],
            5e-2,
        );
    }
}

#[cfg(test)]
mod tests_support {
    use super::*;
    use crate::dataset::View;
    use crate::jade::{from_sdf, sample_sites, Camera, Medium, PointLight};

    pub fn setup() -> (Jade, Dataset) {
        let sdf = |p: V3| p.length() - 1.0;
        let sites = sample_sites(sdf, V3::splat(-1.3), V3::splat(1.3), 2500, 3500, 0.1, 21);
        let mut j = from_sdf(
            sdf,
            &sites,
            Medium {
                sigma_t: [4.0, 7.0, 12.0],
                g: 0.2,
                eta: 1.4,
            },
        );
        for (c, b) in j.surface.base_color.iter_mut().enumerate() {
            *b = [0.8, 0.6 + 0.2 * ((c % 7) as f64 / 7.0), 0.4];
        }
        j.diffuse_share = 0.2;
        let (w, h) = (24u32, 24u32);
        let mut data = Dataset {
            width: w,
            height: h,
            views: Vec::new(),
        };
        for pose in 0..2 {
            let a = pose as f64 * 2.0;
            let pos = V3::new(3.5 * a.cos(), 0.8, 3.5 * a.sin());
            let cam = Camera::look_at(pos, V3::ZERO, V3::new(0.0, 1.0, 0.0), 40.0, w, h);
            for li in 0..2 {
                let light = PointLight {
                    position: V3::new(-3.0 + 6.0 * li as f64, 2.0, -2.0),
                    intensity: [15.0; 3],
                };
                let ls = j.light(light);
                let (img, mask) = j.render(&ls, &cam);
                // Targets off the model so the loss has a gradient.
                let rgba = img
                    .iter()
                    .zip(&mask)
                    .flat_map(|(c, m)| [c[0] * 0.7, c[1] * 1.2, c[2] * 0.9, *m])
                    .collect();
                data.views.push(View {
                    file: String::new(),
                    pose,
                    light_index: li,
                    camera: cam,
                    target: V3::ZERO,
                    fov_y: 40.0,
                    light,
                    rgba,
                });
            }
        }
        (j, data)
    }
}

#[cfg(all(test, feature = "metal"))]
mod metal_tests {
    use super::tests_support::setup;
    use super::*;

    /// The appearance graph on Metal gives the CPU's loss and gradients.
    #[test]
    fn metal_matches_cpu() {
        if !rlx::is_available(rlx::Device::Metal) {
            eprintln!("no Metal device; skipped");
            return;
        }
        let (j, data) = setup();
        let train: Vec<usize> = (0..data.views.len()).collect();
        let base = AppearanceConfig {
            rays_per_step: 96,
            max_segments: 32,
            max_corners: 16,
            steps: 0,
            log_every: 0,
            ..Default::default()
        };
        let mut cpu = AppearanceTrainer::new(j, &data, &train, base.clone());
        let (j2, _) = setup();
        let mut gpu = AppearanceTrainer::new(
            j2,
            &data,
            &train,
            AppearanceConfig {
                device: rlx::Device::Metal,
                ..base
            },
        );
        assert_eq!(
            gpu.device(),
            rlx::Device::Metal,
            "compiled for {:?}, not Metal",
            gpu.device()
        );
        let n = cpu.samples_for(1);
        let picks: Vec<usize> = (0..96).map(|i| (i * 7) % n).collect();
        let (lc, gc) = cpu.loss_and_grad(1, &picks, 1e-10);
        let (lg, gg) = gpu.loss_and_grad(1, &picks, 1e-10);
        assert!(
            (lc - lg).abs() <= 1e-4 * lc.abs().max(1e-3),
            "loss cpu {lc} metal {lg}"
        );
        for (q, (a, b)) in gc.iter().zip(&gg).enumerate() {
            let scale = a.iter().map(|v| v.abs()).fold(0.0f32, f32::max).max(1e-6);
            let err = a
                .iter()
                .zip(b)
                .map(|(x, y)| (x - y).abs())
                .fold(0.0f32, f32::max);
            assert!(
                err <= 2e-3 * scale,
                "{}: max |Δ| {err} vs scale {scale}",
                NAMES[q]
            );
        }
    }
}
