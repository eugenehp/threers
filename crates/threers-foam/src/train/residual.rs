//! The learned correction, fitted after the physics is frozen.
//!
//! A small network reads, per ray, where the hit is (Fourier features), the
//! view and light directions, the shadow, and the logarithms of the three
//! physical terms — surface `S`, single scattering `M`, diffusion `D` — and
//! predicts two gains and an offset:
//!
//! ```text
//! C = gain · (S e^{g_S} + (M + D) e^{g_V} + a)
//! ```
//!
//! Its last layer starts at zero, so training starts from the physics-only
//! render, and switching the network off returns exactly that model.

use rlx::{grad_with_loss, CompiledGraph, DType, Device, Graph, GraphExt, NodeId, Session, Shape};
use rlx_optim::{Adam, Optimizer};

use crate::jade::render::{HitRecord, LightState, RayTerms};
use crate::jade::Jade;
use crate::vec::V3;

use super::rng::Rng;

pub const FREQS: usize = 4;
pub const N_FEATURES: usize = 3 * (1 + 2 * FREQS) + 3 + 3 + 1 + 1 + 9;
const OUT: usize = 9;
const NAMES: [&str; 8] = [
    "r_w1", "r_b1", "r_w2", "r_b2", "r_w3", "r_b3", "r_w4", "r_b4",
];

/// One ray's inputs to the correction.
#[derive(Clone, Debug)]
pub struct ResidualInput {
    pub features: [f32; N_FEATURES],
    pub s: [f32; 3],
    pub m: [f32; 3],
    pub d: [f32; 3],
    /// Light power times exposure.
    pub gain: [f32; 3],
}

impl ResidualInput {
    /// Physics terms of a recorded ray, split as the correction sees them:
    /// `S` the surface, `M` single scattering and `D` diffusion, both
    /// already weighted by `1 − s`.
    pub fn new(
        j: &Jade,
        ls: &LightState,
        rec: &HitRecord,
        terms: &RayTerms,
        gain: [f32; 3],
        center: V3,
        scale: f64,
    ) -> ResidualInput {
        let s_share = j.diffuse_share;
        let mut f = [0f32; N_FEATURES];
        let q = (rec.point - center) * scale;
        let mut k = 0;
        for c in 0..3 {
            f[k] = q[c] as f32;
            k += 1;
            for fr in 0..FREQS {
                let w = std::f64::consts::PI * (1u32 << fr) as f64;
                f[k] = (w * q[c]).sin() as f32;
                f[k + 1] = (w * q[c]).cos() as f32;
                k += 2;
            }
        }
        for c in 0..3 {
            f[k + c] = rec.v[c] as f32;
            f[k + 3 + c] = rec.l[c] as f32;
        }
        k += 6;
        let mut ns = V3::ZERO;
        for (q, &c) in rec.corners.iter().enumerate() {
            ns += j.surface.base_normal[c as usize] * rec.weights[q];
        }
        f[k] = ns.normalize().dot(rec.l) as f32;
        f[k + 1] = (-j.medium.sigma_t[1] * rec.shadow_len).exp() as f32 * rec.shadow_trans as f32;
        k += 2;
        let mut s = [0f32; 3];
        let mut m = [0f32; 3];
        let mut d = [0f32; 3];
        for c in 0..3 {
            s[c] = (terms.specular[c] + s_share * terms.lambert[c]) as f32;
            m[c] = ((1.0 - s_share) * terms.single[c]) as f32;
            d[c] = ((1.0 - s_share) * terms.diffusion[c]) as f32;
            f[k + c] = (s[c] + 1e-4).ln();
            f[k + 3 + c] = (m[c] + 1e-4).ln();
            f[k + 6 + c] = (d[c] + 1e-4).ln();
        }
        let _ = ls;
        ResidualInput {
            features: f,
            s,
            m,
            d,
            gain,
        }
    }

    pub fn physics(&self) -> [f32; 3] {
        [0, 1, 2].map(|c| self.gain[c] * (self.s[c] + self.m[c] + self.d[c]))
    }
}

/// The correction network: three hidden layers.
#[derive(Clone, Debug)]
pub struct Residual {
    pub hidden: usize,
    pub weights: [Vec<f32>; 8],
    /// Where fitting and prediction run.
    pub device: Device,
}

impl Residual {
    pub fn new(hidden: usize, seed: u64) -> Residual {
        let mut rng = Rng::new(seed);
        let mut init = |n_in: usize, n_out: usize, scale: f64| -> Vec<f32> {
            let s = (2.0 / n_in as f64).sqrt() * scale;
            (0..n_in * n_out)
                .map(|_| {
                    let u = rng.next_f64().max(1e-12);
                    let v = rng.next_f64();
                    ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos() * s) as f32
                })
                .collect()
        };
        let h = hidden;
        Residual {
            hidden,
            weights: [
                init(N_FEATURES, h, 1.0),
                vec![0.0; h],
                init(h, h, 1.0),
                vec![0.0; h],
                init(h, h, 1.0),
                vec![0.0; h],
                vec![0.0; h * OUT],
                vec![0.0; OUT],
            ],
            device: Device::Cpu,
        }
    }

    pub fn num_weights(&self) -> usize {
        self.weights.iter().map(|w| w.len()).sum()
    }

    fn shapes(&self) -> [Vec<usize>; 8] {
        let h = self.hidden;
        [
            vec![N_FEATURES, h],
            vec![1, h],
            vec![h, h],
            vec![1, h],
            vec![h, h],
            vec![1, h],
            vec![h, OUT],
            vec![1, OUT],
        ]
    }

    /// Prediction graph for a batch of `b`: inputs `features [b,F]`,
    /// `s`, `m`, `d`, `gain` `[b,3]`; output `[b,3]`.
    fn graph(&self, b: usize) -> (Graph, NodeId, Vec<NodeId>) {
        let mut g = Graph::new("jade_residual");
        let sh = |d: &[usize]| Shape::new(d, DType::F32);
        let shapes = self.shapes();
        let params: Vec<NodeId> = NAMES
            .iter()
            .zip(shapes.iter())
            .map(|(n, s)| g.param(*n, sh(s)))
            .collect();
        let x = g.input("features", sh(&[b, N_FEATURES]));
        let s = g.input("s", sh(&[b, 3]));
        let m = g.input("m", sh(&[b, 3]));
        let d = g.input("d", sh(&[b, 3]));
        let gain = g.input("gain", sh(&[b, 3]));
        let mut h = x;
        for l in 0..3 {
            let z = g.mm(h, params[2 * l]);
            let z = g.add(z, params[2 * l + 1]);
            h = g.silu(z);
        }
        let o = g.mm(h, params[6]);
        let o = g.add(o, params[7]);
        let gs = g.narrow_(o, 1, 0, 3);
        let gv = g.narrow_(o, 1, 3, 3);
        let a = g.narrow_(o, 1, 6, 3);
        let es = g.exp(gs);
        let ev = g.exp(gv);
        let t1 = g.mul(s, es);
        let md = g.add(m, d);
        let t2 = g.mul(md, ev);
        let a = g.mul(a, gain);
        let c = g.add(t1, t2);
        let c = g.mul(c, gain);
        let c = g.add(c, a);
        (g, c, params)
    }

    /// Fit to `(input, target)` pairs. Returns the loss history.
    pub fn fit(
        &mut self,
        data: &[(ResidualInput, [f32; 3])],
        steps: usize,
        batch: usize,
        lr: f32,
        seed: u64,
        log_every: usize,
    ) -> Vec<f32> {
        let (mut g, pred, params) = self.graph(batch);
        let target = g.input("target", Shape::new(&[batch, 3], DType::F32));
        let e = g.sub(pred, target);
        let e2 = g.mul(e, e);
        let eps = g.constant(1e-6, DType::F32);
        let e2 = g.add(e2, eps);
        let l1 = g.sqrt(e2);
        let loss = g.mean(l1, vec![0, 1], false);
        g.set_outputs(vec![loss]);
        let mut c = Session::new(self.device).compile(grad_with_loss(&g, &params));
        let mut opt = Adam::new(lr);
        let mut rng = Rng::new(seed);
        let shapes = self.shapes();
        let mut hist = Vec::new();
        let mut buf = Buffers::new(batch);
        for step in 0..steps {
            buf.clear();
            for i in 0..batch {
                let (inp, t) = &data[rng.below(data.len())];
                buf.push(i, inp);
                buf.target[i * 3..i * 3 + 3].copy_from_slice(t);
            }
            for (n, w) in NAMES.iter().zip(self.weights.iter()) {
                c.set_param(n, w);
            }
            let out = c.run(&[
                ("features", &buf.features),
                ("s", &buf.s),
                ("m", &buf.m),
                ("d", &buf.d),
                ("gain", &buf.gain),
                ("target", &buf.target),
                ("d_output", &[1.0]),
            ]);
            hist.push(out[0][0]);
            if out[1..].iter().all(|g| g.iter().all(|v| v.is_finite())) {
                for (q, w) in self.weights.iter_mut().enumerate() {
                    opt.step(NAMES[q], &shapes[q], w, &out[1 + q]);
                }
            }
            opt.end_iteration();
            if log_every > 0 && (step % log_every == 0 || step + 1 == steps) {
                println!("residual {step:6}: loss {:.5}", out[0][0]);
            }
        }
        hist
    }

    /// Predict for many rays (batched through one compiled graph).
    pub fn predict(&self, inputs: &[ResidualInput]) -> Vec<[f32; 3]> {
        let b = 2048.min(inputs.len().max(1));
        let (mut g, pred, _) = self.graph(b);
        g.set_outputs(vec![pred]);
        let mut c: CompiledGraph = Session::new(self.device).compile(g);
        for (n, w) in NAMES.iter().zip(self.weights.iter()) {
            c.set_param(n, w);
        }
        let mut out = Vec::with_capacity(inputs.len());
        let mut buf = Buffers::new(b);
        for chunk in inputs.chunks(b) {
            buf.clear();
            for (i, inp) in chunk.iter().enumerate() {
                buf.push(i, inp);
            }
            let o = c.run(&[
                ("features", &buf.features),
                ("s", &buf.s),
                ("m", &buf.m),
                ("d", &buf.d),
                ("gain", &buf.gain),
            ]);
            for i in 0..chunk.len() {
                out.push([o[0][i * 3], o[0][i * 3 + 1], o[0][i * 3 + 2]]);
            }
        }
        out
    }
}

struct Buffers {
    features: Vec<f32>,
    s: Vec<f32>,
    m: Vec<f32>,
    d: Vec<f32>,
    gain: Vec<f32>,
    target: Vec<f32>,
}

impl Buffers {
    fn new(b: usize) -> Buffers {
        Buffers {
            features: vec![0.0; b * N_FEATURES],
            s: vec![0.0; b * 3],
            m: vec![0.0; b * 3],
            d: vec![0.0; b * 3],
            gain: vec![0.0; b * 3],
            target: vec![0.0; b * 3],
        }
    }
    fn clear(&mut self) {
        for v in [
            &mut self.features,
            &mut self.s,
            &mut self.m,
            &mut self.d,
            &mut self.gain,
            &mut self.target,
        ] {
            v.iter_mut().for_each(|x| *x = 0.0);
        }
    }
    fn push(&mut self, i: usize, inp: &ResidualInput) {
        self.features[i * N_FEATURES..(i + 1) * N_FEATURES].copy_from_slice(&inp.features);
        self.s[i * 3..i * 3 + 3].copy_from_slice(&inp.s);
        self.m[i * 3..i * 3 + 3].copy_from_slice(&inp.m);
        self.d[i * 3..i * 3 + 3].copy_from_slice(&inp.d);
        self.gain[i * 3..i * 3 + 3].copy_from_slice(&inp.gain);
    }
}
