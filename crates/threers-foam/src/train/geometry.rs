//! The geometry stage: a signed distance network fitted to the images
//! through the foam.
//!
//! - **Initialisation.** The visual hull of the masks on a grid, its signed
//!   distance by a chamfer transform, and foam sites dense near its surface.
//!   The network is first regressed onto that distance.
//! - **Rendering.** Each ray walks the foam; a cell's density is VolSDF's
//!   `σ = Ψ_β(−f(x_i))/β` with `f` the network at the site and Ψ the Laplace
//!   CDF. Opacity is `Σ T_k α_k`, transmittance an exclusive cumulative
//!   product. Colour is a per-site albedo head times Lambertian shading by
//!   the image's light, with the normal `∇f/|∇f|` — computed in the graph by
//!   hand-written backpropagation through the network, so rlx differentiates
//!   the normals too.
//! - **Loss.** Mask L1, photometric L1 inside the mask, and the Eikonal term
//!   `(|∇f| − 1)²` at the sites.
//! - **Refinement.** Sites are resampled in a band around the network's zero
//!   level set, the foam rebuilt, and training continues.
//!
//! The paper also supervises depth and normals with Marigold's monocular
//! predictions; that model is not here, and the masks and light directions
//! of an OLAT capture carry most of the shape for the objects tried.

use rlx::{grad_with_loss, CompiledGraph, DType, Device, Graph, GraphExt, NodeId, Session, Shape};
use rlx_optim::{Adam, Optimizer};

use crate::dataset::Dataset;
use crate::foam::Foam;
use crate::jade::{Jade, Medium};
use crate::vec::V3;

use super::rng::Rng;

#[derive(Clone, Debug)]
pub struct GeometryConfig {
    pub lo: V3,
    pub hi: V3,
    /// Visual hull grid resolution along the longest axis.
    pub grid: usize,
    pub n_volume: usize,
    pub n_surface: usize,
    /// Half-width of the band sites are concentrated in, in world units.
    pub band: f64,
    pub hidden: usize,
    pub freqs: usize,
    pub pretrain_steps: usize,
    pub steps: usize,
    /// Rebuild the foam around the current zero level set after these steps.
    pub refine_at: Vec<usize>,
    pub rays_per_step: usize,
    pub max_samples: usize,
    pub max_cells: usize,
    pub lr: f32,
    pub eikonal_weight: f32,
    pub rgb_weight: f32,
    pub seed: u64,
    pub log_every: usize,
    /// Where the rlx graphs run.
    pub device: Device,
}

impl GeometryConfig {
    pub fn new(lo: V3, hi: V3) -> GeometryConfig {
        GeometryConfig {
            lo,
            hi,
            grid: 64,
            n_volume: 20_000,
            n_surface: 50_000,
            band: 0.06,
            hidden: 64,
            freqs: 4,
            pretrain_steps: 400,
            steps: 1500,
            refine_at: vec![600],
            rays_per_step: 768,
            max_samples: 160,
            max_cells: 24_576,
            lr: 2e-3,
            eikonal_weight: 0.05,
            rgb_weight: 0.5,
            seed: 7,
            log_every: 100,
            device: Device::Cpu,
        }
    }
}

/// A signed distance network: Fourier features, two SiLU layers, a linear
/// output of `[f, albedo logits ×3]`.
#[derive(Clone, Debug)]
pub struct SdfNet {
    pub freqs: usize,
    pub hidden: usize,
    pub w1: Vec<f32>,
    pub b1: Vec<f32>,
    pub w2: Vec<f32>,
    pub b2: Vec<f32>,
    pub w3: Vec<f32>,
    pub b3: Vec<f32>,
    /// Feature scale: inputs are `(x − center)·scale`, so the box maps to ±1.
    pub center: V3,
    pub scale: f64,
}

const OUT: usize = 4;
const NET_NAMES: [&str; 6] = ["w1", "b1", "w2", "b2", "w3", "b3"];

impl SdfNet {
    pub fn new(freqs: usize, hidden: usize, center: V3, scale: f64, rng: &mut Rng) -> SdfNet {
        let p = 3 * (1 + 2 * freqs);
        let mut init = |n_in: usize, n_out: usize| -> Vec<f32> {
            let s = (2.0 / n_in as f64).sqrt();
            (0..n_in * n_out)
                .map(|_| {
                    // Box–Muller.
                    let u = rng.next_f64().max(1e-12);
                    let v = rng.next_f64();
                    ((-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos() * s) as f32
                })
                .collect()
        };
        SdfNet {
            freqs,
            hidden,
            w1: init(p, hidden),
            b1: vec![0.0; hidden],
            w2: init(hidden, hidden),
            b2: vec![0.0; hidden],
            w3: init(hidden, OUT).iter().map(|v| v * 0.1).collect(),
            b3: vec![0.0; OUT],
            center,
            scale,
        }
    }

    pub fn n_features(&self) -> usize {
        3 * (1 + 2 * self.freqs)
    }

    /// Fourier features of `x` and their derivative with respect to the
    /// coordinate each feature depends on.
    pub fn features(&self, x: V3, pe: &mut [f32], dpe: &mut [f32]) {
        let q = (x - self.center) * self.scale;
        let mut k = 0;
        for c in 0..3 {
            pe[k] = q[c] as f32;
            dpe[k] = self.scale as f32;
            k += 1;
            for f in 0..self.freqs {
                let w = std::f64::consts::PI * (1u32 << f) as f64;
                let (s, co) = (w * q[c]).sin_cos();
                pe[k] = s as f32;
                dpe[k] = (w * co * self.scale) as f32;
                pe[k + 1] = co as f32;
                dpe[k + 1] = (-w * s * self.scale) as f32;
                k += 2;
            }
        }
    }

    /// Which coordinate each feature belongs to.
    fn feature_axis(&self) -> Vec<usize> {
        (0..3)
            .flat_map(|c| std::iter::repeat_n(c, 1 + 2 * self.freqs))
            .collect()
    }

    /// `f(x)` on the CPU.
    pub fn eval(&self, x: V3) -> f64 {
        self.eval_full(x)[0] as f64
    }

    pub fn eval_full(&self, x: V3) -> [f32; OUT] {
        let p = self.n_features();
        let h = self.hidden;
        let mut pe = vec![0f32; p];
        let mut dpe = vec![0f32; p];
        self.features(x, &mut pe, &mut dpe);
        let silu = |z: f32| z / (1.0 + (-z).exp());
        let mut h1 = self.b1.clone();
        for i in 0..p {
            for o in 0..h {
                h1[o] += pe[i] * self.w1[i * h + o];
            }
        }
        h1.iter_mut().for_each(|v| *v = silu(*v));
        let mut h2 = self.b2.clone();
        for i in 0..h {
            for o in 0..h {
                h2[o] += h1[i] * self.w2[i * h + o];
            }
        }
        h2.iter_mut().for_each(|v| *v = silu(*v));
        let mut out = [0f32; OUT];
        for o in 0..OUT {
            out[o] = self.b3[o];
            for i in 0..h {
                out[o] += h2[i] * self.w3[i * OUT + o];
            }
        }
        out
    }

    /// Gradient of `f` by central differences.
    pub fn gradient(&self, x: V3, h: f64) -> V3 {
        let e = |d: V3| self.eval(x + d) - self.eval(x - d);
        V3::new(
            e(V3::new(h, 0.0, 0.0)),
            e(V3::new(0.0, h, 0.0)),
            e(V3::new(0.0, 0.0, h)),
        ) / (2.0 * h)
    }

    fn slices(&mut self) -> [&mut Vec<f32>; 6] {
        [
            &mut self.w1,
            &mut self.b1,
            &mut self.w2,
            &mut self.b2,
            &mut self.w3,
            &mut self.b3,
        ]
    }
}

/// Network nodes for `pe` → `[f, albedo logits]`, plus the gradient of `f`
/// with respect to the input position (hand-written backpropagation).
struct NetNodes {
    out: NodeId,
    grad: NodeId,
}

fn net_graph(
    g: &mut Graph,
    net: &SdfNet,
    u: usize,
    pe: NodeId,
    dpe: NodeId,
    axis_sel: NodeId,
) -> (NetNodes, Vec<NodeId>) {
    let p = net.n_features();
    let h = net.hidden;
    let sh = |d: &[usize]| Shape::new(d, DType::F32);
    let w1 = g.param("w1", sh(&[p, h]));
    let b1 = g.param("b1", sh(&[1, h]));
    let w2 = g.param("w2", sh(&[h, h]));
    let b2 = g.param("b2", sh(&[1, h]));
    let w3 = g.param("w3", sh(&[h, OUT]));
    let b3 = g.param("b3", sh(&[1, OUT]));
    let z1 = g.mm(pe, w1);
    let z1 = g.add(z1, b1);
    let h1 = g.silu(z1);
    let z2 = g.mm(h1, w2);
    let z2 = g.add(z2, b2);
    let h2 = g.silu(z2);
    let out = g.mm(h2, w3);
    let out = g.add(out, b3);
    // d silu(z)/dz = σ(z)(1 + z(1 − σ(z))).
    let one = g.constant(1.0, DType::F32);
    let dsilu = |g: &mut Graph, z: NodeId| {
        let s = g.sigmoid(z);
        let oms = g.sub(one, s);
        let t = g.mul(z, oms);
        let t = g.add(one, t);
        g.mul(s, t)
    };
    let w3f = g.narrow_(w3, 1, 0, 1);
    let w3t = g.transpose_(w3f, vec![1, 0]);
    let d2 = dsilu(g, z2);
    let g2 = g.mul(d2, w3t);
    let w2t = g.transpose_(w2, vec![1, 0]);
    let g1 = g.mm(g2, w2t);
    let d1 = dsilu(g, z1);
    let g1 = g.mul(g1, d1);
    let w1t = g.transpose_(w1, vec![1, 0]);
    let gpe = g.mm(g1, w1t);
    let gx = g.mul(gpe, dpe);
    let grad = g.mm(gx, axis_sel);
    let _ = u;
    (NetNodes { out, grad }, vec![w1, b1, w2, b2, w3, b3])
}

/// The geometry stage's result.
pub struct GeometryResult {
    pub net: SdfNet,
    pub log_beta: f32,
    pub history: Vec<f32>,
}

impl GeometryResult {
    /// The foam and inside test for the appearance stage: sites resampled
    /// around the zero level set, normals from the network's gradient.
    pub fn to_jade(
        &self,
        cfg: &GeometryConfig,
        n_volume: usize,
        n_surface: usize,
        medium: Medium,
        seed: u64,
    ) -> Jade {
        let sites = sample_band(
            &self.net, cfg.lo, cfg.hi, n_volume, n_surface, cfg.band, seed,
        );
        let (foam, _) = Foam::new(&sites);
        let vals = eval_many(&self.net, &foam.sites);
        let inside = vals.iter().map(|v| *v < 0.0).collect();
        let mut j = Jade::new(foam, inside, medium);
        let h = j.mean_wall_size().max(1e-6) * 0.25;
        for c in 0..j.surface.position.len() {
            let g = self.net.gradient(j.surface.position[c], h);
            if g.length_sq() > 0.0 {
                j.surface.base_normal[c] = g.normalize();
            }
        }
        j.update_surface();
        j
    }
}

fn eval_many(net: &SdfNet, pts: &[V3]) -> Vec<f64> {
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        pts.par_iter().map(|p| net.eval(*p)).collect()
    }
    #[cfg(not(feature = "parallel"))]
    pts.iter().map(|p| net.eval(*p)).collect()
}

/// Uniform sites plus sites within `band` of `net`'s zero level set, plus a
/// shell.
pub fn sample_band(
    net: &SdfNet,
    lo: V3,
    hi: V3,
    n_volume: usize,
    n_surface: usize,
    band: f64,
    seed: u64,
) -> Vec<V3> {
    let mut rng = Rng::new(seed);
    let ext = hi - lo;
    let mut pts: Vec<V3> = (0..n_volume)
        .map(|_| lo + V3::new(rng.next_f64(), rng.next_f64(), rng.next_f64()).mul_elem(ext))
        .collect();
    let mut got = 0;
    let mut rounds = 0;
    while got < n_surface && rounds < 200 {
        rounds += 1;
        let cand: Vec<V3> = (0..n_surface.max(20_000))
            .map(|_| lo + V3::new(rng.next_f64(), rng.next_f64(), rng.next_f64()).mul_elem(ext))
            .collect();
        let v = eval_many(net, &cand);
        for (p, f) in cand.iter().zip(v) {
            if f.abs() < band && got < n_surface {
                pts.push(*p);
                got += 1;
            }
        }
    }
    let c = (lo + hi) * 0.5;
    let h = ext * 0.6;
    let k = 8;
    for a in 0..=k {
        for b in 0..=k {
            let u = -1.0 + 2.0 * a as f64 / k as f64;
            let v = -1.0 + 2.0 * b as f64 / k as f64;
            for (x, y, z) in [
                (1.0, u, v),
                (-1.0, u, v),
                (u, 1.0, v),
                (u, -1.0, v),
                (u, v, 1.0),
                (u, v, -1.0),
            ] {
                pts.push(c + V3::new(x, y, z).mul_elem(h));
            }
        }
    }
    pts
}

/// Visual hull on a grid and its signed distance (chamfer-propagated
/// Euclidean distance to the nearest voxel of the other label).
pub struct Hull {
    pub lo: V3,
    pub step: f64,
    pub n: [usize; 3],
    pub sdf: Vec<f64>,
}

impl Hull {
    pub fn from_masks(data: &Dataset, lo: V3, hi: V3, res: usize) -> Hull {
        let ext = hi - lo;
        let step = ext.max_elem() / res as f64;
        let n = [0, 1, 2].map(|k| ((ext[k] / step).ceil() as usize).max(2));
        let id = |i: usize, j: usize, k: usize| (k * n[1] + j) * n[0] + i;
        let mut inside = vec![true; n[0] * n[1] * n[2]];
        let center = |i: usize, j: usize, k: usize| {
            lo + V3::new(i as f64 + 0.5, j as f64 + 0.5, k as f64 + 0.5) * step
        };
        // Distinct poses only: every view of a pose has the same mask.
        let mut seen = std::collections::HashSet::new();
        for v in &data.views {
            if !seen.insert(v.pose) {
                continue;
            }
            let cam = &v.camera;
            let (w, h) = (cam.width as f64, cam.height as f64);
            let aspect = w / h;
            for k in 0..n[2] {
                for j in 0..n[1] {
                    for i in 0..n[0] {
                        let x = center(i, j, k);
                        let d = x - cam.position;
                        let z = d.dot(cam.forward);
                        if z <= 0.0 {
                            inside[id(i, j, k)] = false;
                            continue;
                        }
                        let px = d.dot(cam.right) / z / (cam.tan_half_fov * aspect);
                        let py = d.dot(cam.up) / z / cam.tan_half_fov;
                        let sx = ((px + 1.0) * 0.5 * w).floor();
                        let sy = ((1.0 - py) * 0.5 * h).floor();
                        if sx < 0.0 || sy < 0.0 || sx >= w || sy >= h {
                            inside[id(i, j, k)] = false;
                            continue;
                        }
                        if v.pixel(sx as usize, sy as usize)[3] < 0.5 {
                            inside[id(i, j, k)] = false;
                        }
                    }
                }
            }
        }
        // Distance to the nearest voxel of the other label, by repeated
        // relaxation over the 26-neighbourhood (a chamfer transform).
        let big = 1e9;
        let mut dist: Vec<f64> = vec![big; inside.len()];
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    let me = inside[id(i, j, k)];
                    let mut edge = false;
                    for (di, dj, dk) in [
                        (1i64, 0i64, 0i64),
                        (-1, 0, 0),
                        (0, 1, 0),
                        (0, -1, 0),
                        (0, 0, 1),
                        (0, 0, -1),
                    ] {
                        let (a, b, c) = (i as i64 + di, j as i64 + dj, k as i64 + dk);
                        if a < 0
                            || b < 0
                            || c < 0
                            || a >= n[0] as i64
                            || b >= n[1] as i64
                            || c >= n[2] as i64
                        {
                            continue;
                        }
                        if inside[id(a as usize, b as usize, c as usize)] != me {
                            edge = true;
                        }
                    }
                    if edge {
                        dist[id(i, j, k)] = 0.5 * step;
                    }
                }
            }
        }
        for _ in 0..(n[0] + n[1] + n[2]) {
            let mut changed = false;
            for k in 0..n[2] {
                for j in 0..n[1] {
                    for i in 0..n[0] {
                        let me = id(i, j, k);
                        for dk in -1i64..=1 {
                            for dj in -1i64..=1 {
                                for di in -1i64..=1 {
                                    let (a, b, c) = (i as i64 + di, j as i64 + dj, k as i64 + dk);
                                    if a < 0
                                        || b < 0
                                        || c < 0
                                        || a >= n[0] as i64
                                        || b >= n[1] as i64
                                        || c >= n[2] as i64
                                    {
                                        continue;
                                    }
                                    let o = id(a as usize, b as usize, c as usize);
                                    if inside[o] != inside[me] {
                                        continue;
                                    }
                                    let step_len =
                                        step * ((di * di + dj * dj + dk * dk) as f64).sqrt();
                                    let cand = dist[o] + step_len;
                                    if cand < dist[me] - 1e-12 {
                                        dist[me] = cand;
                                        changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let sdf = dist
            .iter()
            .zip(&inside)
            .map(|(d, &ins)| if ins { -d } else { *d })
            .collect();
        Hull { lo, step, n, sdf }
    }

    /// Trilinear signed distance.
    pub fn eval(&self, x: V3) -> f64 {
        let q = (x - self.lo) / self.step - V3::splat(0.5);
        let n = self.n;
        let cl = |v: f64, m: usize| v.clamp(0.0, (m - 1) as f64 - 1e-9);
        let (fx, fy, fz) = (cl(q[0], n[0]), cl(q[1], n[1]), cl(q[2], n[2]));
        let (i, j, k) = (fx as usize, fy as usize, fz as usize);
        let (i1, j1, k1) = (
            (i + 1).min(n[0] - 1),
            (j + 1).min(n[1] - 1),
            (k + 1).min(n[2] - 1),
        );
        let (tx, ty, tz) = (fx - i as f64, fy - j as f64, fz - k as f64);
        let id = |i: usize, j: usize, k: usize| (k * n[1] + j) * n[0] + i;
        let s = &self.sdf;
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let c00 = lerp(s[id(i, j, k)], s[id(i1, j, k)], tx);
        let c10 = lerp(s[id(i, j1, k)], s[id(i1, j1, k)], tx);
        let c01 = lerp(s[id(i, j, k1)], s[id(i1, j, k1)], tx);
        let c11 = lerp(s[id(i, j1, k1)], s[id(i1, j1, k1)], tx);
        lerp(lerp(c00, c10, ty), lerp(c01, c11, ty), tz)
    }
}

/// Fit the geometry. Prints progress every `log_every` steps.
pub fn fit_geometry(data: &Dataset, train_views: &[usize], cfg: &GeometryConfig) -> GeometryResult {
    let mut rng = Rng::new(cfg.seed);
    let hull = Hull::from_masks(data, cfg.lo, cfg.hi, cfg.grid);
    let center = (cfg.lo + cfg.hi) * 0.5;
    let scale = 2.0 / (cfg.hi - cfg.lo).max_elem();
    let mut net = SdfNet::new(cfg.freqs, cfg.hidden, center, scale, &mut rng);
    pretrain(&mut net, &hull, cfg, &mut rng);
    if cfg.log_every > 0 {
        let probe = sample_band(&net, cfg.lo, cfg.hi, 0, 2000, cfg.band, cfg.seed + 1);
        let err: f64 = probe
            .iter()
            .map(|p| (net.eval(*p) - hull.eval(*p)).abs())
            .sum::<f64>()
            / probe.len().max(1) as f64;
        println!(
            "geometry: pretrained on the visual hull, mean |f − hull| near the surface {err:.4}"
        );
    }

    // Sites around the hull, then around the network's own zero set.
    let hull_net = |x: V3| hull.eval(x);
    let mut sites = crate::jade::sample_sites(
        hull_net,
        cfg.lo,
        cfg.hi,
        cfg.n_volume,
        cfg.n_surface,
        cfg.band,
        cfg.seed + 2,
    );
    let mut foam = Foam::new(&sites).0;
    let mut log_beta = (0.02f32).ln();
    let mut log_gain = 0.0f32;
    let mut opt = Adam::new(cfg.lr);
    let mut beta_opt = Adam::new(cfg.lr * 2.0);
    let mut history = Vec::new();
    let (r, k, u) = (cfg.rays_per_step, cfg.max_samples, cfg.max_cells);
    let p = net.n_features();
    let (graph, nodes) = geometry_graph(&net, r, k, u, cfg);
    let mut compiled: CompiledGraph =
        Session::new(cfg.device).compile(grad_with_loss(&graph, &nodes));
    let axis = net.feature_axis();
    let mut sel = vec![0f32; p * 3];
    for (i, &a) in axis.iter().enumerate() {
        sel[i * 3 + a] = 1.0;
    }

    for step in 0..cfg.steps {
        if cfg.refine_at.contains(&step) {
            sites = sample_band(
                &net,
                cfg.lo,
                cfg.hi,
                cfg.n_volume,
                cfg.n_surface,
                cfg.band,
                cfg.seed + 3 + step as u64,
            );
            foam = Foam::new(&sites).0;
            if cfg.log_every > 0 {
                println!(
                    "geometry {step:5}: foam rebuilt around the zero level set ({} cells)",
                    foam.len()
                );
            }
        }
        let vi = train_views[rng.below(train_views.len())];
        let view = &data.views[vi];
        let cam = &view.camera;
        let start = foam.locate(cam.position, 0);
        let (w, h) = (cam.width as usize, cam.height as usize);

        let mut idx = vec![0f32; r * k];
        let mut delta = vec![0f32; r * k];
        let mut target_mask = vec![0f32; r];
        let mut target_rgb = vec![0f32; r * 3];
        let mut cell_slot: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
        let mut cells: Vec<u32> = Vec::new();
        for ri in 0..r {
            let (x, y) = (rng.below(w), rng.below(h));
            let px = view.pixel(x, y);
            target_mask[ri] = if px[3] >= 0.5 { 1.0 } else { 0.0 };
            for c in 0..3 {
                target_rgb[ri * 3 + c] = px[c] * target_mask[ri];
            }
            let d = cam.ray(x as f64 + rng.next_f64(), y as f64 + rng.next_f64());
            let Some((t0, t1)) = ray_box(cam.position, d, cfg.lo, cfg.hi) else {
                continue;
            };
            let mut si = 0;
            foam.walk(start, cam.position, d, 0.0, t1, |cell, a, b| {
                if b <= t0 {
                    return true;
                }
                if si >= k {
                    return false;
                }
                let a = a.max(t0);
                let slot = match cell_slot.get(&cell) {
                    Some(&s) => s,
                    None => {
                        if cells.len() >= u {
                            return false;
                        }
                        cell_slot.insert(cell, cells.len());
                        cells.push(cell);
                        cells.len() - 1
                    }
                };
                idx[ri * k + si] = slot as f32;
                delta[ri * k + si] = (b - a) as f32;
                si += 1;
                true
            });
        }
        let mut pe = vec![0f32; u * p];
        let mut dpe = vec![0f32; u * p];
        let mut ldir = vec![0f32; u * 3];
        let mut einv = vec![0f32; u];
        for (s, &cell) in cells.iter().enumerate() {
            let x = foam.sites[cell as usize];
            net.features(x, &mut pe[s * p..(s + 1) * p], &mut dpe[s * p..(s + 1) * p]);
            let lv = view.light.position - x;
            ldir[s * 3..s * 3 + 3].copy_from_slice(&lv.normalize().to_f32());
            einv[s] = (view.light.intensity[0] / lv.length_sq()) as f32;
        }
        let mut cell_mask = vec![0f32; u];
        cell_mask[..cells.len()].iter_mut().for_each(|v| *v = 1.0);

        for (name, v) in NET_NAMES.iter().zip(net.slices()) {
            compiled.set_param(name, v);
        }
        compiled.set_param("log_beta", &[log_beta]);
        compiled.set_param("log_gain", &[log_gain]);
        let out = compiled.run(&[
            ("pe", &pe),
            ("dpe", &dpe),
            ("axis_sel", &sel),
            ("idx", &idx),
            ("delta", &delta),
            ("ldir", &ldir),
            ("einv", &einv),
            ("cell_mask", &cell_mask),
            ("target_mask", &target_mask),
            ("target_rgb", &target_rgb),
            ("d_output", &[1.0]),
        ]);
        let loss = out[0][0];
        let grads = &out[1..];
        let shapes = [
            vec![p, net.hidden],
            vec![1, net.hidden],
            vec![net.hidden, net.hidden],
            vec![1, net.hidden],
            vec![net.hidden, OUT],
            vec![1, OUT],
        ];
        if grads.iter().all(|g| g.iter().all(|v| v.is_finite())) {
            for (q, v) in net.slices().into_iter().enumerate() {
                opt.step(NET_NAMES[q], &shapes[q], v, &grads[q]);
            }
            beta_opt.step(
                "log_beta",
                &[1],
                std::slice::from_mut(&mut log_beta),
                &grads[6],
            );
            beta_opt.step(
                "log_gain",
                &[1],
                std::slice::from_mut(&mut log_gain),
                &grads[7],
            );
            log_beta = log_beta.clamp((1e-3f32).ln(), (0.2f32).ln());
        }
        opt.end_iteration();
        beta_opt.end_iteration();
        history.push(loss);
        if cfg.log_every > 0 && (step % cfg.log_every == 0 || step + 1 == cfg.steps) {
            println!(
                "geometry {step:5}: loss {loss:.5}  β {:.4}  cells/batch {}",
                log_beta.exp(),
                cells.len()
            );
        }
    }
    GeometryResult {
        net,
        log_beta,
        history,
    }
}

/// Regress the network onto the hull's signed distance (clamped to a band,
/// which is all the hull knows reliably).
fn pretrain(net: &mut SdfNet, hull: &Hull, cfg: &GeometryConfig, rng: &mut Rng) {
    let p = net.n_features();
    let b = 4096;
    let mut g = Graph::new("sdf_pretrain");
    let sh = |d: &[usize]| Shape::new(d, DType::F32);
    let pe = g.input("pe", sh(&[b, p]));
    let dpe = g.input("dpe", sh(&[b, p]));
    let sel = g.input("axis_sel", sh(&[p, 3]));
    let target = g.input("target", sh(&[b, 1]));
    let (nn, params) = net_graph(&mut g, net, b, pe, dpe, sel);
    let f = g.narrow_(nn.out, 1, 0, 1);
    let e = g.sub(f, target);
    let e2 = g.mul(e, e);
    let loss = g.mean(e2, vec![0, 1], false);
    g.set_outputs(vec![loss]);
    let mut c = Session::new(cfg.device).compile(grad_with_loss(&g, &params));
    let mut opt = Adam::new(3e-3);
    let axis = net.feature_axis();
    let mut selv = vec![0f32; p * 3];
    for (i, &a) in axis.iter().enumerate() {
        selv[i * 3 + a] = 1.0;
    }
    let ext = cfg.hi - cfg.lo;
    let shapes = [
        vec![p, net.hidden],
        vec![1, net.hidden],
        vec![net.hidden, net.hidden],
        vec![1, net.hidden],
        vec![net.hidden, OUT],
        vec![1, OUT],
    ];
    for _ in 0..cfg.pretrain_steps {
        let mut pev = vec![0f32; b * p];
        let mut dpev = vec![0f32; b * p];
        let mut t = vec![0f32; b];
        for i in 0..b {
            let x = cfg.lo + V3::new(rng.next_f64(), rng.next_f64(), rng.next_f64()).mul_elem(ext);
            net.features(
                x,
                &mut pev[i * p..(i + 1) * p],
                &mut dpev[i * p..(i + 1) * p],
            );
            t[i] = hull.eval(x).clamp(-0.3, 0.3) as f32;
        }
        for (name, v) in NET_NAMES.iter().zip(net.slices()) {
            c.set_param(name, v);
        }
        let out = c.run(&[
            ("pe", &pev),
            ("dpe", &dpev),
            ("axis_sel", &selv),
            ("target", &t),
            ("d_output", &[1.0]),
        ]);
        for (q, v) in net.slices().into_iter().enumerate() {
            opt.step(NET_NAMES[q], &shapes[q], v, &out[1 + q]);
        }
        opt.end_iteration();
    }
}

fn geometry_graph(
    net: &SdfNet,
    r: usize,
    k: usize,
    u: usize,
    cfg: &GeometryConfig,
) -> (Graph, Vec<NodeId>) {
    let p = net.n_features();
    let f32t = DType::F32;
    let mut g = Graph::new("foam_geometry");
    let sh = |d: &[usize]| Shape::new(d, DType::F32);
    let pe = g.input("pe", sh(&[u, p]));
    let dpe = g.input("dpe", sh(&[u, p]));
    let sel = g.input("axis_sel", sh(&[p, 3]));
    let idx = g.input("idx", sh(&[r * k]));
    let delta = g.input("delta", sh(&[r, k]));
    let ldir = g.input("ldir", sh(&[u, 3]));
    let einv = g.input("einv", sh(&[u, 1]));
    let cell_mask = g.input("cell_mask", sh(&[u, 1]));
    let target_mask = g.input("target_mask", sh(&[r, 1]));
    let target_rgb = g.input("target_rgb", sh(&[r, 3]));
    let (nn, mut params) = net_graph(&mut g, net, u, pe, dpe, sel);
    let log_beta = g.param("log_beta", sh(&[1, 1]));
    params.push(log_beta);

    let one = g.constant(1.0, f32t);
    let half = g.constant(0.5, f32t);
    let f = g.narrow_(nn.out, 1, 0, 1);
    let alb = g.narrow_(nn.out, 1, 1, 3);
    let alb = g.sigmoid(alb);
    // σ = Ψ_β(−f)/β, Ψ the Laplace CDF: 0.5 + 0.5·sign(s)(1 − e^{−|s|/β}).
    let beta = g.exp(log_beta);
    let s = g.neg(f);
    let sa = g.abs(s);
    let eps = g.constant(1e-9, f32t);
    let sa_e = g.add(sa, eps);
    let sign = g.div(s, sa_e);
    let ex = g.div(sa, beta);
    let ex = g.neg(ex);
    let ex = g.exp(ex);
    let t = g.sub(one, ex);
    let t = g.mul(t, sign);
    let t = g.mul(t, half);
    let psi = g.add(half, t);
    let sigma = g.div(psi, beta);

    // Normals and shading per cell.
    let gn = g.mul(nn.grad, nn.grad);
    let gn = g.sum(gn, vec![1], true);
    let e12 = g.constant(1e-12, f32t);
    let gn_e = g.add(gn, e12);
    let gl = g.sqrt(gn_e);
    let ginv = g.rsqrt(gn_e);
    let n = g.mul(nn.grad, ginv);
    let nl = g.mul(n, ldir);
    let nl = g.sum(nl, vec![1], true);
    let nl = g.relu(nl);
    let shade = g.mul(nl, einv);
    let amb = g.constant(0.02, f32t);
    let shade = g.add(shade, amb);
    let col = g.mul(alb, shade);

    // Along the rays.
    let sg = g.gather_(sigma, idx, 0);
    let sg = g.reshape_(sg, vec![r as i64, k as i64]);
    let tau = g.mul(sg, delta);
    let ntau = g.neg(tau);
    let keep = g.exp(ntau);
    let tr = g.cumprod_(keep, 1, true);
    let alpha = g.sub(one, keep);
    let w = g.mul(tr, alpha);
    let opacity = g.sum(w, vec![1], true);
    let cg = g.gather_(col, idx, 0);
    let cg = g.reshape_(cg, vec![r as i64, k as i64, 3]);
    let w3 = g.reshape_(w, vec![r as i64, k as i64, 1]);
    let cw = g.mul(cg, w3);
    let rgb = g.sum(cw, vec![1], false);

    let ceps = g.constant(1e-6, f32t);
    let l1 = |g: &mut Graph, a: NodeId, b: NodeId| {
        let d = g.sub(a, b);
        let d2 = g.mul(d, d);
        let d2 = g.add(d2, ceps);
        g.sqrt(d2)
    };
    let lm = l1(&mut g, opacity, target_mask);
    let lm = g.mean(lm, vec![0, 1], false);
    // Photometric inside the mask, with the light's power learned as a gain.
    let log_gain = g.param("log_gain", sh(&[1, 1]));
    params.push(log_gain);
    let gain = g.exp(log_gain);
    let rgb = g.mul(rgb, gain);
    let lr = l1(&mut g, rgb, target_rgb);
    let lr = g.mul(lr, target_mask);
    let lr = g.mean(lr, vec![0, 1], false);
    let rw = g.constant(cfg.rgb_weight as f64, f32t);
    let lr = g.mul(lr, rw);
    let ek = g.sub(gl, one);
    let ek = g.mul(ek, ek);
    let ek = g.mul(ek, cell_mask);
    let ek_sum = g.sum(ek, vec![0, 1], false);
    let nmask = g.sum(cell_mask, vec![0, 1], false);
    let nmask = g.add(nmask, one);
    let ek = g.div(ek_sum, nmask);
    let ew = g.constant(cfg.eikonal_weight as f64, f32t);
    let ek = g.mul(ek, ew);
    let loss = g.add(lm, lr);
    let loss = g.add(loss, ek);
    g.set_outputs(vec![loss]);
    (g, params)
}

/// Entry and exit of a ray through an axis-aligned box.
pub fn ray_box(o: V3, d: V3, lo: V3, hi: V3) -> Option<(f64, f64)> {
    let mut t0: f64 = 0.0;
    let mut t1 = f64::INFINITY;
    for a in 0..3 {
        let inv = 1.0 / d[a];
        let (mut ta, mut tb) = ((lo[a] - o[a]) * inv, (hi[a] - o[a]) * inv);
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        t0 = t0.max(ta);
        t1 = t1.min(tb);
    }
    (t1 > t0).then_some((t0, t1))
}
