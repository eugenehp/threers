//! Training the Neural Deformable Optimizer without any simulation data: the
//! incremental potential after each learned move is the loss.
//!
//! A pool of small cloths — panels and tubes, pinned, dropped and pulled
//! about by random colliders, of random fabrics — is simulated by the
//! network itself. Every training step moves some of them on by one
//! iteration. The loss `G(X + ΔX(θ))` depends on the weights only through
//! `ΔX`, so its derivative is `∇G(X + ΔX) · ∂ΔX/∂θ`: the solver supplies the
//! first factor, held constant, and rlx differentiates the second. The
//! physics never passes through autodiff.

use super::net::{NedoNet, Scratch, FEATURES, LONGER};
use super::{Implicit, Solver};
use crate::{Cloth, Collider, Fabric, Frame, Pose, Shape, Vec3, Wind};
use rayon::prelude::*;
use rlx::{grad_with_loss, CompiledGraph, DType, Graph, GraphExt, NodeId, Session, Shape as Dims};
use rlx_optim::{Adam, Muon, Optimizer};
use std::sync::Arc;

pub use rlx::Device;

#[derive(Clone, Debug)]
pub struct TrainConfig {
    pub width: usize,
    pub steps: usize,
    /// Cloths moved on in each training step, and kept in all.
    pub batch: usize,
    pub pool: usize,
    /// The most particles in one cloth.
    pub particles: usize,
    /// The most time steps in a row a cloth is trained on. Longer rollouts
    /// than 16 or so made the network worse on cloths it had not seen.
    pub horizon: u32,
    /// Muon's learning rate, falling along a cosine to `last_lr`; vectors
    /// (biases and gains) learn by Adam at three times it. rlx's Muon scales
    /// its updates by the root of the matrix's longer side, so this moves
    /// weights faster than the same number does elsewhere.
    pub lr: f32,
    pub last_lr: f32,
    /// Adam for every weight, in place of Muon for the matrices.
    pub adam: bool,
    pub seed: u64,
    pub device: Device,
}

impl Default for TrainConfig {
    fn default() -> TrainConfig {
        TrainConfig {
            width: 48,
            steps: 100_000,
            batch: 8,
            pool: 12,
            particles: 500,
            horizon: 16,
            lr: 2e-5,
            last_lr: 2e-7,
            adam: false,
            seed: 1,
            device: Device::Cpu,
        }
    }
}

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u32 << 24) as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    fn log(&mut self, a: f32, b: f32) -> f32 {
        self.range(a.ln(), b.ln()).exp()
    }
    fn chance(&mut self, p: f32) -> bool {
        self.f() < p
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 32) as usize % n
    }
    fn vec(&mut self) -> Vec3 {
        Vec3::new(self.f() - 0.5, self.f() - 0.5, self.f() - 0.5) * 2.0
    }
    fn frame(&mut self) -> Frame {
        let axis = self.vec();
        Frame::axis_angle(axis, self.range(0.0, std::f32::consts::TAU))
    }
}

/// Something carried back and forth.
#[derive(Clone, Copy)]
struct Sway {
    amp: Vec3,
    rate: f32,
    phase: f32,
    spin: Vec3,
}
impl Sway {
    fn new(rng: &mut Rng, size: f32) -> Sway {
        Sway {
            amp: rng.vec() * size,
            rate: rng.range(1.0, 9.0),
            phase: rng.range(0.0, std::f32::consts::TAU),
            spin: rng.vec() * rng.range(0.0, 1.5),
        }
    }
    fn at(&self, t: f32) -> (Vec3, Frame) {
        let s = (self.rate * t + self.phase).sin() - self.phase.sin();
        (
            self.amp * s,
            Frame::axis_angle(self.spin, self.spin.length() * s),
        )
    }
}

/// A cloth being simulated by the network.
struct Instance {
    cloth: Cloth,
    st: Implicit,
    pins: Vec<(usize, Vec3)>,
    pin_sway: Sway,
    movers: Vec<(Vec3, Frame, Sway)>,
    h: f32,
    budget: u32,
    k: u32,
    steps_left: u32,
    first: f32,
    /// Log₁₀ of the last time step's fall in residual.
    fall: Option<f32>,
}

/// A mesh of about `cell`-sized triangles: a panel or a tube, its particles
/// off the grid and its diagonals mixed so the network sees every valence.
fn mesh(rng: &mut Rng, most: usize, cell: f32, fabric: Fabric) -> (Cloth, bool) {
    let tube = rng.chance(0.3);
    let nx = 6 + rng.below(20);
    let ny = 5 + rng.below((most / (nx + 1)).clamp(6, 30) - 5);
    let ny = ny.min(most / (nx + 1) - 1);
    let columns = if tube { nx } else { nx + 1 };
    let jitter = if rng.chance(0.5) { 0.0 } else { 0.22 * cell };
    let radius = nx as f32 * cell / std::f32::consts::TAU;
    let (mut p, mut m) = (Vec::new(), Vec::new());
    for j in 0..=ny {
        for i in 0..columns {
            let edge = j == 0 || j == ny || (!tube && (i == 0 || i == nx));
            let (mut u, mut v) = (i as f32 * cell, j as f32 * cell);
            if !edge {
                u += rng.range(-jitter, jitter);
                v += rng.range(-jitter, jitter);
            }
            m.push([u, v]);
            p.push(if tube {
                let a = u / radius;
                Vec3::new(
                    radius * a.cos(),
                    v - 0.5 * ny as f32 * cell,
                    radius * a.sin(),
                )
            } else {
                Vec3::new(u - 0.5 * nx as f32 * cell, 0.0, v - 0.5 * ny as f32 * cell)
            });
        }
    }
    let mut tris = Vec::new();
    let mixed = rng.below(3);
    for j in 0..ny {
        for i in 0..nx {
            let at = |i: usize, j: usize| (j * columns + i % columns) as u32;
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            let other = match mixed {
                0 => false,
                1 => (i + j) % 2 == 1,
                _ => rng.chance(0.5),
            };
            if other {
                tris.extend([[a, b, d], [b, c, d]]);
            } else {
                tris.extend([[a, b, c], [a, c, d]]);
            }
        }
    }
    (Cloth::from_mesh(&p, &m, &m, &tris, fabric), tube)
}

impl Instance {
    fn new(rng: &mut Rng, cfg: &TrainConfig, horizon: u32) -> Instance {
        let cell = rng.log(0.008, 0.045);
        let warp = rng.log(5.0, 500.0);
        let bend = rng.log(1e-7, 1e-3);
        let fabric = Fabric {
            name: "training",
            density: rng.log(0.04, 0.8),
            warp_stiffness: warp,
            weft_stiffness: warp * rng.range(0.5, 1.0),
            shear_stiffness: rng.log(4.0, 150.0),
            warp_bending: bend,
            weft_bending: bend * rng.range(0.7, 1.0),
            friction: rng.range(0.1, 1.2),
            ..Fabric::COTTON
        };
        let (mut cloth, tube) = mesh(rng, cfg.particles, cell, fabric);
        let s = &mut cloth.settings;
        s.solver = Solver::Nedo;
        s.implicit.yarn_stiffness = 500.0;
        s.implicit.contact_stiffness = rng.log(5e2, 4e3);
        s.implicit.collider_stiffness = rng.log(1e3, 4e3);
        s.self_collision = rng.chance(0.75);
        s.aerodynamics = rng.chance(0.7);
        if rng.chance(0.4) {
            s.wind = Wind::new(rng.vec() * 6.0, 0.4, 1.0, 1.0, rng.next() as u32);
        }
        // set down somewhere, turned, and at times stretched or crumpled
        let turn = rng.frame();
        let (stretch, noise) = match rng.below(4) {
            0 => (
                Vec3::new(rng.range(0.75, 1.25), 1.0, rng.range(0.75, 1.25)),
                0.0,
            ),
            1 => (Vec3::new(1.0, 1.0, 1.0), rng.range(0.0, 0.3) * cell),
            _ => (Vec3::new(1.0, 1.0, 1.0), 0.02 * cell),
        };
        let upright = tube && rng.chance(0.7);
        let placed: Vec<Vec3> = cloth
            .rest_positions()
            .iter()
            .map(|p| {
                let q = Vec3::new(p.x * stretch.x, p.y * stretch.y, p.z * stretch.z)
                    + rng.vec() * noise;
                if upright {
                    q
                } else {
                    turn.apply(q)
                }
            })
            .collect();
        cloth.set_positions(&placed);
        let size = placed.iter().map(|p| p.length()).fold(0.0, f32::max);
        let low = placed.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        match rng.below(4) {
            0 => {}
            1 => {
                // a side of it
                let n = rng.vec().normalize_or_zero();
                let far = placed.iter().map(|p| p.dot(n)).fold(f32::MIN, f32::max);
                for (i, p) in placed.iter().enumerate() {
                    if p.dot(n) > far - 0.8 * cell {
                        cloth.pin(i);
                    }
                }
            }
            _ => {
                for _ in 0..1 + rng.below(4) {
                    let i = rng.below(placed.len());
                    cloth.pin(i);
                }
            }
        }
        if rng.chance(0.4) {
            let gap = rng.range(0.002, 0.05);
            cloth.add_collider(Collider::ground(low - gap));
        }
        let mut movers = Vec::new();
        let count = if upright { 1 } else { rng.below(3) };
        for _ in 0..count {
            let r = size * rng.range(0.15, 0.6);
            let (shape, at, frame) = if upright {
                // a limb in a sleeve
                let around = placed
                    .iter()
                    .map(|p| (p.x * p.x + p.z * p.z).sqrt())
                    .fold(f32::MAX, f32::min);
                let shape = Shape::Capsule {
                    half_length: 2.0 * size,
                    radius: around * rng.range(0.6, 0.95),
                };
                (shape, Vec3::ZERO, Frame::IDENTITY)
            } else {
                let shape = match rng.below(4) {
                    0 | 1 => Shape::Sphere { radius: r },
                    2 => Shape::Capsule {
                        half_length: r,
                        radius: 0.5 * r,
                    },
                    _ => Shape::Box {
                        half: Vec3::new(r, 0.6 * r, 0.8 * r),
                        rounding: 0.15 * r,
                    },
                };
                let below = Vec3::new(
                    rng.range(-0.4, 0.4) * size,
                    low - 1.75 * r - 0.01,
                    rng.range(-0.4, 0.4) * size,
                );
                (shape, below, rng.frame())
            };
            let c = Collider::new(
                shape,
                Pose {
                    position: at,
                    frame,
                },
            )
            .with_friction(rng.range(0.1, 1.2));
            cloth.add_collider(c);
            let reach = if upright { 0.3 } else { 0.8 };
            let mut sway = Sway::new(rng, reach * size);
            if upright {
                sway.spin *= 0.3;
            }
            movers.push((at, frame, sway));
        }
        let pins = cloth.pins().into_iter().map(|i| (i, placed[i])).collect();
        let amp = if rng.chance(0.5) { 0.0 } else { size };
        let st = cloth.build_implicit();
        let mut it = Instance {
            cloth,
            st,
            pins,
            pin_sway: Sway::new(rng, amp),
            movers,
            h: if rng.chance(0.7) {
                1.0 / 300.0
            } else {
                rng.log(1.0 / 600.0, 1.0 / 120.0)
            },
            budget: [10, 20, 30][rng.below(3)],
            k: 0,
            steps_left: horizon,
            first: 0.0,
            fall: None,
        };
        it.begin();
        it
    }

    fn begin(&mut self) {
        let t = self.cloth.time() + self.h;
        let (shift, turn) = self.pin_sway.at(t);
        for &(i, p) in &self.pins {
            self.cloth.move_pin(i, turn.apply(p) + shift);
        }
        let fixed = self.cloth.colliders().len() - self.movers.len();
        for (k, (p, f, s)) in self.movers.iter().enumerate() {
            let (shift, turn) = s.at(t);
            self.cloth.collider_mut(fixed + k).set_pose(Pose {
                position: *p + shift,
                frame: Frame {
                    x: turn.apply(f.x),
                    y: turn.apply(f.y),
                    z: turn.apply(f.z),
                },
            });
        }
        if self.cloth.settings.aerodynamics {
            self.cloth.sample_wind(t);
        }
        self.cloth
            .begin_implicit(&mut self.st, 0.0, 1.0, self.h, false);
        self.k = 0;
        self.look();
        self.st.first_scale();
    }

    /// The gradient where it stands, gathering contact pairs as needed.
    fn look(&mut self) {
        if self.st.sheet.self_collision && self.st.contact.stale(&self.st.x) {
            let q = self.st.contact.query;
            self.st.gather(q.max(3.5 * self.st.contact.radius));
        }
        let mut g = std::mem::take(&mut self.st.g);
        self.st.gradient(&self.st.x, &mut g, None);
        self.st.g = g;
    }

    /// One iteration by `net`. Returns the network's inputs, and the
    /// potential's slope where the move ended, scaled by the slope before it.
    fn iterate(&mut self, net: &NedoNet, s: &mut Scratch) -> (Vec<f32>, Vec<Vec3>, bool) {
        let st = &mut self.st;
        let (mut feat, mut dir) = (Vec::new(), Vec::new());
        st.features(&mut feat);
        let before = st.rms(&st.g);
        if self.k == 0 {
            self.first = before;
        }
        let sheet = &st.sheet;
        let l = net.forward(&feat, &sheet.start, &sheet.nbr, &sheet.free, s, &mut dir);
        let scale = st.next_scale(l);
        let d: Vec<Vec3> = dir
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .map(|(i, v)| {
                if sheet.free[i] {
                    Vec3::new(v[0], v[1], v[2]) * scale
                } else {
                    st.y[i] - st.x[i]
                }
            })
            .collect();
        let longest = d.iter().map(|d| d.length()).fold(0.0, f32::max);
        st.advance(d, scale);
        self.look();
        let st = &self.st;
        let after = st.rms(&st.g);
        // Every cloth counts alike whatever its stiffness and size, so the
        // slope is divided by one the network had no hand in: the slope
        // before the move. (Dividing by the slope's own length would make a
        // wild overshoot cost no more than a slight one, and the steps the
        // network takes grow until it diverges.)
        let norm = before.max(1e-20) * (3.0 * st.g.len() as f32).sqrt();
        // a cloth solved to the last bits of its positions pulls in random
        // directions; there is nothing to learn from those
        let m = &st.sheet.membrane;
        let noise = 2e-8 * (m.warp + m.weft + 4.0 * m.mu);
        let trust = after * after / (after * after + noise * noise);
        let cap = (10.0 * before / after.max(1e-20)).min(1.0);
        let up = st.g.iter().map(|g| *g * (trust * cap / norm)).collect();
        let sane = after.is_finite()
            && longest < 3.0 * st.sheet.spacing
            && after < 1e3 * self.first.max(noise)
            && st.x.iter().all(|x| x.is_finite());
        (feat, up, sane)
    }

    /// After an iteration: on to the next time step if the budget is spent.
    /// False when the cloth is done with.
    fn proceed(&mut self) -> bool {
        self.k += 1;
        if self.k < self.budget {
            return true;
        }
        self.fall = Some(
            (self.st.rms(&self.st.g) / self.first.max(1e-20))
                .max(1e-9)
                .log10(),
        );
        self.cloth.end_implicit(&self.st);
        self.cloth.finish_step(0);
        self.steps_left -= 1;
        if self.steps_left == 0 {
            return false;
        }
        self.begin();
        true
    }
}

fn graph(w: usize, n: usize) -> (Graph, Vec<NodeId>) {
    let mut g = Graph::new("nedo");
    let f = |d: &[usize]| Dims::new(d, DType::F32);
    let feat = g.input("feat", f(&[n, FEATURES]));
    // the mean over neighbours and the mean over free particles, as matrices:
    // dense, but a product the size of a training cloth costs next to nothing
    let near = g.input("near", f(&[n, n]));
    let pool = g.input("pool", f(&[1, n]));
    let slope = g.input("slope", f(&[n, 3]));
    let p: Vec<NodeId> = NedoNet::layout(w)
        .iter()
        .map(|(name, s)| g.param(*name, f(s)))
        .collect();
    let eps = g.constant(1e-5, DType::F32);
    let linear = |g: &mut Graph, x, w, b| {
        let y = g.mm(x, w);
        g.add(y, b)
    };
    let norm = |g: &mut Graph, x, gain, bias| {
        let m = g.mean(x, vec![1], true);
        let c = g.sub(x, m);
        let c2 = g.mul(c, c);
        let v = g.mean(c2, vec![1], true);
        let v = g.add(v, eps);
        let s = g.sqrt(v);
        let y = g.div(c, s);
        let y = g.mul(y, gain);
        g.add(y, bias)
    };
    let h = linear(&mut g, feat, p[0], p[1]);
    let h = g.silu(h);
    let v = linear(&mut g, h, p[2], p[3]);
    let m = g.mm(near, v);
    let m = norm(&mut g, m, p[4], p[5]);
    let h = linear(&mut g, m, p[6], p[7]);
    let h = g.silu(h);
    let a = linear(&mut g, h, p[8], p[9]);
    let v = g.add(v, a);
    let d = norm(&mut g, v, p[10], p[11]);
    let d = linear(&mut g, d, p[12], p[13]);
    let d = g.silu(d);
    let d = g.mm(d, p[14]);
    let l = g.mm(pool, v);
    let l = linear(&mut g, l, p[15], p[16]);
    let l = g.silu(l);
    let l = g.mm(l, p[17]);
    let half = g.constant(1.0 / LONGER as f64, DType::F32);
    let most = g.constant(LONGER as f64, DType::F32);
    let l = g.mul(l, half);
    let l = g.tanh(l);
    let l = g.mul(l, most);
    let s = g.exp(l);
    let e = g.mul(d, slope);
    let e = g.mul(e, s);
    let loss = g.sum(e, vec![0, 1], false);
    g.set_outputs(vec![loss]);
    (g, p)
}

/// The weights' gradients for one cloth, through rlx.
struct Differ {
    /// The same graph for a few sizes of cloth, smallest first.
    graphs: Vec<(usize, CompiledGraph)>,
    layout: Vec<&'static str>,
}

struct Sample {
    feat: Vec<f32>,
    slope: Vec<Vec3>,
    start: Vec<u32>,
    nbr: Vec<u32>,
    free: Vec<bool>,
}

impl Differ {
    fn new(width: usize, most: usize, device: Device) -> Differ {
        Differ {
            graphs: [most.div_ceil(4), most.div_ceil(2), most]
                .into_iter()
                .map(|n| {
                    let (g, p) = graph(width, n);
                    (n, Session::new(device).compile(grad_with_loss(&g, &p)))
                })
                .collect(),
            layout: NedoNet::layout(width)
                .iter()
                .map(|(name, _)| *name)
                .collect(),
        }
    }

    /// `Σ slope · dir · e^l` over the sample turned by `turn`, and its
    /// gradients. The network has no built-in sense of direction and should
    /// learn none of the world's, so training turns every sample at random.
    fn run(&mut self, net: &NedoNet, s: &Sample, turn: Frame) -> (f32, Vec<Vec<f32>>) {
        let count = s.free.len();
        let (n, graph) = self
            .graphs
            .iter_mut()
            .find(|(n, _)| *n >= count)
            .expect("a graph for the largest cloth");
        let n = *n;
        let mut feat = vec![0f32; n * FEATURES];
        for (a, c) in feat
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(s.feat.as_chunks::<3>().0.iter())
        {
            a.copy_from_slice(&turn.apply(Vec3::new(c[0], c[1], c[2])).to_array());
        }
        let mut near = vec![0f32; n * n];
        let mut pool = vec![0f32; n];
        let mut slope = vec![0f32; n * 3];
        let free = s.free.iter().filter(|f| **f).count().max(1) as f32;
        for i in 0..count {
            let mine = &s.nbr[s.start[i] as usize..s.start[i + 1] as usize];
            for &q in mine {
                near[i * n + q as usize] = 1.0 / mine.len() as f32;
            }
            if s.free[i] {
                pool[i] = 1.0 / free;
                slope[3 * i..3 * i + 3].copy_from_slice(&turn.apply(s.slope[i]).to_array());
            }
        }
        for (name, v) in self.layout.iter().zip(&net.params) {
            graph.set_param(name, v);
        }
        let mut out = graph.run(&[
            ("feat", &feat),
            ("near", &near),
            ("pool", &pool),
            ("slope", &slope),
            ("d_output", &[1.0]),
        ]);
        let grads = out.split_off(1);
        (out[0][0], grads)
    }
}

/// What a stretch of training did.
#[derive(Clone, Copy, Debug, Default)]
pub struct Progress {
    pub step: usize,
    /// Mean log₁₀ of the residual after a time step's iterations over the
    /// residual before them, in the training pool: −1 is a tenfold fall.
    pub fall: f32,
    /// Cloths thrown away because they blew up.
    pub failures: usize,
    pub horizon: u32,
}

/// Trains a network, calling `watch` with it every `every` steps.
pub fn train(
    cfg: &TrainConfig,
    start: Option<NedoNet>,
    every: usize,
    mut watch: impl FnMut(Progress, &NedoNet),
) -> NedoNet {
    let mut rng = Rng::new(cfg.seed);
    let mut net = start.unwrap_or_else(|| NedoNet::random(cfg.width, cfg.seed));
    let shapes = NedoNet::layout(net.width());
    // what is handed out is a running mean of the weights
    let mut mean = net.clone();
    let mut differs: Vec<Differ> = (0..cfg.batch)
        .map(|_| Differ::new(net.width(), cfg.particles, cfg.device))
        .collect();
    let mut muon = Muon::new(cfg.lr);
    let mut adam = Adam::new(cfg.lr);
    let unlock = (cfg.steps / 25).max(1);
    let longest = cfg.horizon.max(1).ilog2() as usize;
    let horizon = |step: usize, rng: &mut Rng| {
        let top = (step / unlock).min(longest);
        1u32 << (top.saturating_sub(5) + rng.below(top.min(5) + 1))
    };
    let mut pool: Vec<Instance> = (0..cfg.pool)
        .map(|_| Instance::new(&mut rng, cfg, 1))
        .collect();
    let mut scratch: Vec<Scratch> = (0..cfg.batch).map(|_| Scratch::default()).collect();
    let mut order: Vec<usize> = (0..cfg.pool).collect();
    let (mut fall, mut falls, mut failures) = (0.0, 0, 0);
    // the running size of one cloth's gradient
    let mut usual = 0.0f32;
    // the weights at the last few healthy looks, oldest first, and how far
    // the learning rate has come down since the start
    let mut healthy = vec![net.clone()];
    let mut ease = 1.0f32;
    for step in 0..cfg.steps {
        let t = step as f32 / cfg.steps as f32;
        let lr =
            cfg.last_lr + 0.5 * (cfg.lr - cfg.last_lr) * (1.0 + (std::f32::consts::PI * t).cos());
        for i in 0..cfg.batch {
            let j = i + rng.below(cfg.pool - i);
            order.swap(i, j);
        }
        let chosen = &order[..cfg.batch];
        let mut picked: Vec<(usize, &mut Instance)> = pool
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| chosen.contains(i))
            .collect();
        let turns: Vec<Frame> = (0..cfg.batch).map(|_| rng.frame()).collect();
        let done: Vec<(Option<Vec<Vec<f32>>>, bool)> = picked
            .par_iter_mut()
            .zip(&mut scratch)
            .zip(&mut differs)
            .zip(&turns)
            .map(|((((_, it), s), differ), turn)| {
                it.fall = None;
                let (feat, slope, sane) = it.iterate(&net, s);
                // a cloth that flies apart is still a lesson, while its
                // numbers last
                if !sane
                    && !slope
                        .iter()
                        .all(|g| g.is_finite() && g.length_squared() <= 101.0)
                {
                    return (None, false);
                }
                let sheet = &it.st.sheet;
                let sample = Sample {
                    feat,
                    slope,
                    start: sheet.start.clone(),
                    nbr: sheet.nbr.clone(),
                    free: sheet.free.clone(),
                };
                let (_, grads) = differ.run(&net, &sample, *turn);
                (Some(grads), sane && it.proceed())
            })
            .collect();
        let mut grads: Vec<Vec<f32>> = net.params.iter().map(|p| vec![0.0; p.len()]).collect();
        let mut count = 0;
        for ((_, it), (sample, alive)) in picked.iter_mut().zip(done) {
            if let Some(f) = it.fall {
                fall += f;
                falls += 1;
            }
            if let Some(mine) = sample {
                // A cloth flying apart has a gradient as large as its
                // move, and would decide the whole batch's direction.
                let size = mine.iter().flatten().map(|v| v * v).sum::<f32>().sqrt();
                if size.is_finite() {
                    let most = if usual > 0.0 { 2.0 * usual } else { size };
                    let clip = if size > most { most / size } else { 1.0 };
                    usual = if usual > 0.0 {
                        0.998 * usual + 0.002 * size.min(most)
                    } else {
                        size
                    };
                    count += 1;
                    for (a, b) in grads.iter_mut().flatten().zip(mine.iter().flatten()) {
                        *a += b * clip;
                    }
                }
            }
            if !alive {
                failures += (it.steps_left > 0) as usize;
                let hz = horizon(step, &mut rng);
                **it = Instance::new(&mut rng, cfg, hz);
            }
        }
        if count > 0 {
            grads.iter_mut().flatten().for_each(|g| *g /= count as f32);
            if grads.iter().flatten().all(|v| v.is_finite()) {
                muon.set_lr(lr * ease);
                adam.set_lr(ease * if cfg.adam { lr } else { 3.0 * lr });
                for (((name, shape), p), g) in shapes.iter().zip(&mut net.params).zip(&grads) {
                    if cfg.adam || shape[0] == 1 {
                        adam.step(name, shape, p, g);
                    } else {
                        muon.step(name, shape, p, g);
                    }
                }
                adam.end_iteration();
                muon.end_iteration();
                let keep = (step as f32 / (step as f32 + 10.0)).min(0.999);
                for (m, p) in mean
                    .params
                    .iter_mut()
                    .flatten()
                    .zip(net.params.iter().flatten())
                {
                    *m = *m * keep + p * (1.0 - keep);
                }
            }
        }
        if (step + 1) % every == 0 || step + 1 == cfg.steps {
            let p = Progress {
                step: step + 1,
                fall: fall / falls.max(1) as f32,
                failures,
                horizon: 1 << (step / unlock).min(longest),
            };
            watch(p, &mean);
            // More than one iteration in a hundred blowing up is a network on
            // its way out, and it does not find its way back by itself.
            if failures * 100 > every * cfg.batch {
                net = healthy[0].clone();
                mean = net.clone();
                healthy.truncate(1);
                ease *= 0.6;
                usual = 0.0;
                muon = Muon::new(cfg.lr);
                adam = Adam::new(cfg.lr);
                pool = (0..cfg.pool)
                    .map(|_| Instance::new(&mut rng, cfg, 1))
                    .collect();
            } else {
                healthy.push(mean.clone());
                if healthy.len() > 4 {
                    healthy.remove(0);
                }
            }
            (fall, falls, failures) = (0.0, 0, 0);
        }
    }
    mean
}

/// How well a solver does on cloths it was not trained on: the same scenes
/// for everyone, simulated by the baseline, each time step solved afresh by
/// `solver` from the baseline's state. Returns each cloth's mean log₁₀ fall in
/// residual after `iterations`, best first.
pub fn evaluate(solver: Solver, net: &Arc<NedoNet>, iterations: u32, seed: u64) -> Vec<f32> {
    let cfg = TrainConfig {
        particles: 900,
        ..TrainConfig::default()
    };
    let mut falls: Vec<f32> = (0..32u64)
        .into_par_iter()
        .map(|i| {
            let mut rng = Rng::new(seed.wrapping_mul(1009).wrapping_add(i));
            let mut it = Instance::new(&mut rng, &cfg, 1);
            it.cloth.settings.solver = solver;
            // the contestant runs its own history over consecutive steps
            let mut sum = 0.0;
            let mut count = 0;
            for step in 0..24 {
                if step > 0 {
                    it.begin();
                }
                let mut truth = it.st.clone();
                for k in 0..iterations {
                    it.st.iterate(solver, net, k == 0);
                }
                let mut g = Vec::new();
                it.st.gradient(&it.st.x, &mut g, None);
                if step >= 8 {
                    sum += (it.st.rms(&g) / it.st.stats.first_residual.max(1e-20))
                        .max(1e-9)
                        .log10();
                    count += 1;
                }
                for k in 0..40 {
                    truth.iterate(Solver::Descent, net, k == 0);
                }
                it.st.x.copy_from_slice(&truth.x);
                it.cloth.end_implicit(&it.st);
                it.cloth.finish_step(0);
            }
            let v = sum / count as f32;
            if v.is_finite() {
                v
            } else {
                9.0
            }
        })
        .collect();
    falls.sort_by(f32::total_cmp);
    falls
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The graph rlx differentiates is the network the solver runs, and its
    /// gradients are that network's.
    #[test]
    fn graph_matches_the_network() {
        let mut rng = Rng::new(5);
        let cfg = TrainConfig {
            particles: 120,
            ..TrainConfig::default()
        };
        let mut net = NedoNet::random(12, 3);
        net.params
            .iter_mut()
            .flatten()
            .for_each(|v| *v += 0.05 * (rng.f() - 0.5));
        let samples: Vec<Sample> = (0..2)
            .map(|_| {
                let mut it = Instance::new(&mut rng, &cfg, 1);
                it.iterate(&net, &mut Scratch::default());
                let (feat, slope, _) = it.iterate(&net, &mut Scratch::default());
                let s = &it.st.sheet;
                Sample {
                    feat,
                    slope,
                    start: s.start.clone(),
                    nbr: s.nbr.clone(),
                    free: s.free.clone(),
                }
            })
            .collect();
        let mut differ = Differ::new(12, 300, Device::Cpu);
        for s in &samples {
            let turn = rng.frame();
            // the same sum by the plain network
            let loss = |net: &NedoNet| -> f64 {
                let v3 = |c: &[f32]| turn.apply(Vec3::new(c[0], c[1], c[2]));
                let feat: Vec<f32> = s
                    .feat
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|c| v3(c).to_array())
                    .collect();
                let mut dir = Vec::new();
                let l = net.forward(
                    &feat,
                    &s.start,
                    &s.nbr,
                    &s.free,
                    &mut Scratch::default(),
                    &mut dir,
                );
                let sum: f64 = dir
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .zip(&s.slope)
                    .zip(&s.free)
                    .filter(|(_, f)| **f)
                    .map(|((d, g), _)| Vec3::new(d[0], d[1], d[2]).dot(turn.apply(*g)) as f64)
                    .sum();
                sum * (l as f64).exp()
            };
            let (got, grads) = differ.run(&net, s, turn);
            let want = loss(&net);
            assert!(
                (got as f64 - want).abs() < 1e-4 * (1.0 + want.abs()),
                "{got} {want}"
            );
            for (k, g) in grads.iter().enumerate() {
                let size = g.iter().map(|v| v * v).sum::<f32>().sqrt();
                assert!(size > 0.0, "parameter {k} has a gradient");
                // along the gradient itself
                let step = 2e-2 / size;
                let at = |e: f32| {
                    let mut n = net.clone();
                    n.params[k].iter_mut().zip(g).for_each(|(p, g)| *p += e * g);
                    loss(&n)
                };
                let fd = (at(step) - at(-step)) / (2.0 * step as f64);
                let an = (size * size) as f64;
                assert!(
                    (fd - an).abs() < 0.02 * an + 1e-5,
                    "parameter {k}: {fd} {an}"
                );
            }
        }
    }
}
