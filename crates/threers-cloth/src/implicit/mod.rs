//! Implicit Euler for the cloth, by minimising the incremental potential
//!
//! `G(X) = ‖X − Y‖²_M / 2h² + E(X)`
//!
//! of inertia, a stable neo-Hookean membrane with stiff yarns, hinge bending,
//! contact and friction. Two optimizers take the same steps down it: a
//! preconditioned conjugate gradient, and a small network that has learned to
//! (the Neural Deformable Optimizer). Every move of either is cut by *Divide
//! and Truncate*, so a sheet that starts without intersections never has any.

pub(crate) mod contact;
pub(crate) mod energy;
#[cfg(feature = "gpu")]
pub mod gpu;
pub(crate) mod net;
#[cfg(feature = "train")]
pub mod train;

use crate::collide::{Collider, Pose, Shape};
use crate::fabric::Fabric;
use crate::math::Vec3;
use contact::{slip_slope, SelfContact, RELAX};
use energy::{Bend, Membrane, Triangle};
use net::{NedoNet, Scratch, HISTORY};
use std::sync::{Arc, OnceLock};

/// How a cloth is solved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Solver {
    /// Small-step XPBD: the default.
    #[default]
    Xpbd,
    /// Implicit Euler by Jacobi-preconditioned conjugate gradient: two
    /// gradients an iteration.
    Descent,
    /// Implicit Euler by the Neural Deformable Optimizer: one gradient and
    /// one pass of the network an iteration.
    Nedo,
}

impl Solver {
    pub const ALL: [Solver; 3] = [Solver::Xpbd, Solver::Descent, Solver::Nedo];

    pub fn name(self) -> &'static str {
        match self {
            Solver::Xpbd => "xpbd",
            Solver::Descent => "descent",
            Solver::Nedo => "nedo",
        }
    }
    pub fn by_name(name: &str) -> Option<Solver> {
        Solver::ALL
            .into_iter()
            .find(|s| s.name().eq_ignore_ascii_case(name))
    }
}

/// Settings of the implicit solvers ([`Solver::Descent`] and
/// [`Solver::Nedo`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImplicitSettings {
    /// The longest time step, s; [`Cloth::step`](crate::Cloth::step) is cut
    /// into as many as it takes.
    pub step: f32,
    /// Optimizer iterations per time step: more is more accurate.
    pub iterations: u32,
    /// Where the cloth starts to push itself away, m.
    pub contact_radius: f32,
    /// Where colliders start to push it away, m.
    pub collider_radius: f32,
    /// `k` in the contact energy `k (r − d)³`, N/m², for the cloth against
    /// itself…
    pub contact_stiffness: f32,
    /// …and against colliders.
    pub collider_stiffness: f32,
    /// Yarns stiffer than this, N/m, are solved as this stiff: a cloth's
    /// weight stretches it well under a percent either way, and real tensile
    /// stiffness costs many times the iterations.
    pub yarn_stiffness: f32,
    /// Slip slower than this, m/s, counts as sticking.
    pub friction_speed: f32,
}

impl ImplicitSettings {
    /// For a mesh whose edges are about `spacing` long.
    pub fn for_spacing(spacing: f32) -> ImplicitSettings {
        ImplicitSettings {
            step: 1.0 / 300.0,
            iterations: 10,
            contact_radius: (0.2 * spacing).clamp(5e-4, 3e-3),
            collider_radius: (0.3 * spacing).clamp(1e-3, 5e-3),
            contact_stiffness: 1e3,
            collider_stiffness: 2e3,
            yarn_stiffness: 200.0,
            friction_speed: 0.01,
        }
    }
}

/// What the implicit solver did in the last time step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImplicitStats {
    /// Root-mean-square force left on a particle, N, after the predictor…
    pub first_residual: f32,
    /// …and before the last iteration.
    pub residual: f32,
    /// Vertex–triangle and edge–edge pairs within the query radius.
    pub pairs: usize,
    /// Times the pairs were gathered.
    pub gathers: usize,
    /// Gradients evaluated.
    pub gradients: usize,
}

/// The network [`Solver::Nedo`] uses unless told otherwise.
pub fn default_net() -> Arc<NedoNet> {
    static NET: OnceLock<Arc<NedoNet>> = OnceLock::new();
    NET.get_or_init(|| {
        Arc::new(NedoNet::from_bytes(include_bytes!("nedo.bin")).expect("the shipped weights"))
    })
    .clone()
}

/// A collider over one time step.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Obstacle {
    pub shape: Shape,
    pub from: Pose,
    pub to: Pose,
    pub friction: f32,
}

/// The sheet's constants: what the potential is made of.
#[derive(Clone, Debug)]
pub(crate) struct Sheet {
    pub fabric: Fabric,
    pub settings: ImplicitSettings,
    pub self_collision: bool,
    pub membrane: Membrane,
    pub tris: Vec<Triangle>,
    pub bends: Vec<Bend>,
    pub mass: Vec<f32>,
    pub free: Vec<bool>,
    /// Mesh neighbours, compressed.
    pub start: Vec<u32>,
    pub nbr: Vec<u32>,
    pub spacing: f32,
}

impl Sheet {
    /// The inverse of a vertex's typical stiffness in a time step of `h`,
    /// inertia and membrane: a gradient times this is about one Jacobi move.
    pub fn softness(&self, h: f32) -> f32 {
        let m = &self.membrane;
        let inertia = self.mass.iter().sum::<f32>() / (h * h);
        let elastic: f32 = self
            .tris
            .iter()
            .flat_map(|t| t.grad.map(|g| (t.area, g)))
            .map(|(area, [a, b])| {
                area * ((m.mu + m.lambda) * (a * a + b * b) + m.warp * a * a + m.weft * b * b)
            })
            .sum();
        self.mass.len() as f32 / (inertia + elastic).max(1e-20)
    }
    pub fn membrane_of(f: &Fabric, s: &ImplicitSettings) -> Membrane {
        Membrane {
            mu: f.shear_stiffness.min(s.yarn_stiffness),
            lambda: f.shear_stiffness.min(s.yarn_stiffness),
            warp: f.warp_stiffness.min(s.yarn_stiffness),
            weft: f.weft_stiffness.min(s.yarn_stiffness),
        }
    }
    /// Compressed neighbour lists of a triangle mesh.
    pub fn neighbours(n: usize, tris: &[[u32; 3]]) -> (Vec<u32>, Vec<u32>) {
        let mut half: Vec<[u32; 2]> = tris
            .iter()
            .flat_map(|t| (0..3).flat_map(|k| [[t[k], t[(k + 1) % 3]], [t[(k + 1) % 3], t[k]]]))
            .collect();
        half.sort_unstable();
        half.dedup();
        let mut start = vec![0u32; n + 1];
        for h in &half {
            start[h[0] as usize + 1] += 1;
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        (start, half.iter().map(|h| h[1]).collect())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Implicit {
    pub sheet: Sheet,
    /// The mesh the state was built for.
    pub topology: u32,
    pub contact: SelfContact,
    pub obstacles: Vec<Obstacle>,
    pub h: f32,
    pub x: Vec<Vec3>,
    /// Where the time step started.
    pub x0: Vec<Vec3>,
    /// The inertial prediction.
    pub y: Vec<Vec3>,
    pub g: Vec<Vec3>,
    /// Newest first.
    pub past_g: [Vec<Vec3>; HISTORY],
    pub past_d: [Vec<Vec3>; HISTORY],
    /// The network's step length, m; zero until a time step's first gradient.
    pub scale: f32,
    pub last_v: Vec<Vec3>,
    pub stats: ImplicitStats,
    feat: Vec<f32>,
    dir: Vec<f32>,
    scratch: Scratch,
    d: Vec<Vec3>,
    cg: Cg,
}

#[derive(Clone, Debug, Default)]
struct Cg {
    diag: Vec<f32>,
    p: Vec<Vec3>,
    z: Vec<Vec3>,
    last_g: Vec<Vec3>,
    trial: Vec<Vec3>,
    trial_g: Vec<Vec3>,
    gz: f64,
}

/// `v` with its length squashed to its inverse hyperbolic sine: about the
/// same while short, its logarithm when long.
#[inline]
fn squash(v: Vec3) -> [f32; 3] {
    let a = v.length().min(1e6);
    if a < 1e-3 {
        return v.to_array();
    }
    (v * ((a + (a * a + 1.0).sqrt()).ln() / a)).to_array()
}

impl Implicit {
    pub fn new(sheet: Sheet, contact: SelfContact, topology: u32) -> Implicit {
        let n = sheet.mass.len();
        let zero = vec![Vec3::ZERO; n];
        Implicit {
            sheet,
            topology,
            contact,
            obstacles: Vec::new(),
            h: 0.0,
            x: zero.clone(),
            x0: zero.clone(),
            y: zero.clone(),
            g: zero.clone(),
            past_g: std::array::from_fn(|_| zero.clone()),
            past_d: std::array::from_fn(|_| zero.clone()),
            scale: 0.0,
            last_v: zero.clone(),
            stats: ImplicitStats::default(),
            feat: Vec::new(),
            dir: Vec::new(),
            scratch: Scratch::default(),
            d: zero,
            cg: Cg::default(),
        }
    }

    /// Starts a time step of `h` from positions `x` with velocities `v`,
    /// gravity's and the air's change to them already in. `held` says where
    /// each pinned particle goes. `cut` keeps the start free of
    /// intersections (training goes without).
    pub fn begin(
        &mut self,
        x: &[Vec3],
        v: &[Vec3],
        gravity: Vec3,
        h: f32,
        held: &[(u32, Vec3)],
        cut: bool,
    ) {
        self.h = h;
        self.scale = 0.0;
        self.x.copy_from_slice(x);
        self.x0.copy_from_slice(x);
        self.stats = ImplicitStats::default();
        let gl2 = gravity.length_squared();
        let mut far = 0.0f32;
        for i in 0..x.len() {
            self.y[i] = x[i] + v[i] * h;
            // vertex block descent's adaptive start: as much of gravity as
            // the vertex actually fell with in the last step
            let mut d = v[i] * h;
            if gl2 > 0.0 {
                let before = v[i] - gravity * h;
                let a = (before - self.last_v[i]).dot(gravity) / (h * gl2);
                d -= gravity * (h * h * (1.0 - a.clamp(0.0, 1.0)));
            }
            self.last_v[i] = if self.sheet.free[i] {
                v[i] - gravity * h
            } else {
                v[i]
            };
            self.d[i] = d;
            far = far.max(d.length_squared());
        }
        for &(i, to) in held {
            self.y[i as usize] = to;
            self.d[i as usize] = to - x[i as usize];
            far = far.max(self.d[i as usize].length_squared());
        }
        if !cut {
            for (x, d) in self.x.iter_mut().zip(&self.d) {
                *x += *d;
            }
        }
        if self.sheet.self_collision {
            let r = self.contact.radius;
            let q = (2.6 * far.sqrt() + 2.0 * r).clamp(3.5 * r, self.sheet.spacing.max(3.5 * r));
            if self.contact.query < q || self.contact.query > 2.0 * q || self.contact.stale(&self.x)
            {
                self.gather(q);
            }
        }
        if cut {
            let mut d = std::mem::take(&mut self.d);
            for _ in 0..3 {
                let want: Vec<Vec3> = d.clone();
                self.cut(&mut d);
                let mut left = 0.0f32;
                for i in 0..d.len() {
                    self.x[i] += d[i];
                    d[i] = want[i] - d[i];
                    left = left.max(d[i].length_squared());
                }
                if !self.sheet.self_collision || !self.contact.stale(&self.x) || left < 1e-12 {
                    break;
                }
                self.gather(self.contact.query);
            }
            self.d = d;
        }
    }

    fn gather(&mut self, query: f32) {
        self.contact.gather(&self.x, query);
        self.stats.pairs = self.contact.pairs.len();
        self.stats.gathers += 1;
    }

    /// `∇G` at `x`: zero on held particles. With `diag`, also a bound on each
    /// particle's curvature.
    pub fn gradient(&self, x: &[Vec3], g: &mut Vec<Vec3>, mut diag: Option<&mut Vec<f32>>) {
        let s = &self.sheet;
        let ih2 = 1.0 / (self.h * self.h);
        g.clear();
        g.extend((0..x.len()).map(|i| (x[i] - self.y[i]) * (s.mass[i] * ih2)));
        if let Some(diag) = diag.as_deref_mut() {
            diag.clear();
            diag.extend(s.mass.iter().map(|m| m * ih2));
        }
        let m = &s.membrane;
        for t in &s.tris {
            let f = t.gradient(m, x);
            for k in 0..3 {
                g[t.v[k] as usize] += f[k];
            }
            if let Some(diag) = diag.as_deref_mut() {
                for k in 0..3 {
                    let [a, b] = t.grad[k];
                    diag[t.v[k] as usize] += t.area
                        * ((m.mu + m.lambda) * (a * a + b * b) + m.warp * a * a + m.weft * b * b);
                }
            }
        }
        for b in &s.bends {
            let Some((s, d)) = b.slope(x) else { continue };
            for k in 0..4 {
                g[b.v[k] as usize] += d[k] * s;
            }
            if let Some(diag) = diag.as_deref_mut() {
                for k in 0..4 {
                    diag[b.v[k] as usize] += b.k * d[k].length_squared();
                }
            }
        }
        let eps = self.h * s.settings.friction_speed;
        if s.self_collision {
            let kc = s.settings.contact_stiffness;
            let mut moved = Vec::with_capacity(x.len());
            self.contact.moved(x, &mut moved);
            for q in &self.contact.pairs {
                if q.at_least(&moved) > q.radius {
                    continue;
                }
                let gap = q.gap(x);
                let deep = q.radius - gap.distance;
                if deep <= 0.0 {
                    continue;
                }
                let load = 3.0 * kc * deep * deep;
                let mut slip = Vec3::ZERO;
                for k in 0..4 {
                    let i = q.v[k] as usize;
                    slip += (x[i] - self.x0[i]) * gap.w[k];
                }
                let slip = slip - gap.normal * slip.dot(gap.normal);
                let rub = s.fabric.friction * load * slip_slope(slip.length(), eps);
                let f = slip * rub - gap.normal * load;
                for k in 0..4 {
                    let i = q.v[k] as usize;
                    g[i] += f * gap.w[k];
                    if let Some(diag) = diag.as_deref_mut() {
                        diag[i] += (6.0 * kc * deep + rub) * gap.w[k] * gap.w[k];
                    }
                }
            }
        }
        let (kc, r) = (s.settings.collider_stiffness, s.settings.collider_radius);
        for o in &self.obstacles {
            for i in 0..x.len() {
                if !s.free[i] {
                    continue;
                }
                let local = o.to.to_local(x[i]);
                let (dist, n) = o.shape.distance(local);
                let deep = r - dist;
                if deep <= 0.0 {
                    continue;
                }
                let n = o.to.frame.apply(n);
                let load = 3.0 * kc * deep * deep;
                // the point of the collider now under the particle was here
                let was = o.from.to_world(local);
                let slip = (x[i] - self.x0[i]) - (x[i] - was);
                let slip = slip - n * slip.dot(n);
                let rub = o.friction * load * slip_slope(slip.length(), eps);
                g[i] += slip * rub - n * load;
                if let Some(diag) = diag.as_deref_mut() {
                    diag[i] += 6.0 * kc * deep + rub;
                }
            }
        }
        for (g, &f) in g.iter_mut().zip(&s.free) {
            if !f {
                *g = Vec3::ZERO;
            }
        }
    }

    /// The potential's smooth part — inertia, membrane, bending and contact,
    /// without friction — for tests and measurements.
    #[cfg(test)]
    pub fn potential(&self, x: &[Vec3]) -> f64 {
        let s = &self.sheet;
        let ih2 = 0.5 / (self.h as f64 * self.h as f64);
        let mut e: f64 = (0..x.len())
            .filter(|&i| s.free[i])
            .map(|i| (x[i] - self.y[i]).length_squared() as f64 * s.mass[i] as f64 * ih2)
            .sum();
        e += s.tris.iter().map(|t| t.energy(&s.membrane, x)).sum::<f64>();
        e += s.bends.iter().map(|b| b.energy(x)).sum::<f64>();
        if s.self_collision {
            for q in &self.contact.pairs {
                let deep = (q.radius - q.gap(x).distance).max(0.0) as f64;
                e += s.settings.contact_stiffness as f64 * deep.powi(3);
            }
        }
        for o in &self.obstacles {
            for i in (0..x.len()).filter(|&i| s.free[i]) {
                let (d, _) = o.shape.distance(o.to.to_local(x[i]));
                let deep = (s.settings.collider_radius - d).max(0.0) as f64;
                e += s.settings.collider_stiffness as f64 * deep.powi(3);
            }
        }
        e
    }

    pub fn rms(&self, g: &[Vec3]) -> f32 {
        let (mut sum, mut n) = (0.0f64, 0usize);
        for (g, &f) in g.iter().zip(&self.sheet.free) {
            if f {
                sum += g.length_squared() as f64;
                n += 1;
            }
        }
        (sum / (3 * n.max(1)) as f64).sqrt() as f32
    }

    /// Cuts a move so nothing passes through anything on the way.
    fn cut(&mut self, d: &mut [Vec3]) {
        self.cut_colliders(d, true);
        if self.sheet.self_collision {
            self.contact.truncate(&self.x, d);
        }
        self.cut_colliders(d, false);
    }

    /// Colliders are convex, so a vertex that stays outside the plane
    /// touching the nearest point stays outside. `slide` takes the move into
    /// the plane out of it; without, the whole move is shortened.
    fn cut_colliders(&self, d: &mut [Vec3], slide: bool) {
        for o in &self.obstacles {
            for i in 0..d.len() {
                if !self.sheet.free[i] {
                    continue;
                }
                let (dist, n) = o.shape.distance(o.to.to_local(self.x[i]));
                let n = o.to.frame.apply(n);
                let into = -d[i].dot(n);
                let room = RELAX * dist.max(0.0);
                if into > room {
                    if slide {
                        d[i] += n * (into - room);
                    } else {
                        d[i] *= room / into;
                    }
                }
            }
        }
    }

    /// Fills the network's inputs from the current gradient and the history.
    pub fn features(&self, out: &mut Vec<f32>) {
        let ig = 1.0 / self.rms(&self.g).max(1e-20);
        let id = 1.0 / self.scale;
        out.clear();
        // a good solve leaves past gradients thousands of times the current
        // one, so long vectors go in as their logarithm
        for i in 0..self.g.len() {
            out.extend(squash(self.g[i] * ig));
            for p in &self.past_g {
                out.extend(squash(p[i] * ig));
            }
            for p in &self.past_d {
                out.extend(squash(p[i] * id));
            }
        }
    }

    /// Starts a time step's step lengths from one Jacobi move. Carrying on
    /// from the last step's instead would start from where that one had
    /// converged to, far too short, and teach the network to lengthen every
    /// first step whatever it sees.
    pub fn first_scale(&mut self) {
        self.scale = (self.rms(&self.g) * self.sheet.softness(self.h)).clamp(1e-10, 0.1);
    }

    /// The step length after the network's change to it.
    pub fn next_scale(&self, l: f32) -> f32 {
        (self.scale * l.exp()).clamp(1e-10, 0.1)
    }

    /// Applies a move that has been cut and remembers it.
    pub fn advance(&mut self, d: Vec<Vec3>, scale: f32) {
        for (x, d) in self.x.iter_mut().zip(&d) {
            *x += *d;
        }
        self.past_g.rotate_right(1);
        self.past_d.rotate_right(1);
        std::mem::swap(&mut self.past_g[0], &mut self.g);
        self.g.resize(d.len(), Vec3::ZERO);
        self.past_d[0].copy_from_slice(&d);
        for (d, &f) in self.past_d[0].iter_mut().zip(&self.sheet.free) {
            if !f {
                *d = Vec3::ZERO;
            }
        }
        self.scale = scale;
        self.d = d;
    }

    /// One iteration. `first` starts a time step.
    pub fn iterate(&mut self, solver: Solver, net: &NedoNet, first: bool) {
        if self.sheet.self_collision && self.contact.stale(&self.x) {
            self.gather(self.contact.query);
        }
        let mut g = std::mem::take(&mut self.g);
        let mut diag = std::mem::take(&mut self.cg.diag);
        let descent = solver == Solver::Descent;
        self.gradient(&self.x, &mut g, descent.then_some(&mut diag));
        self.g = g;
        self.cg.diag = diag;
        self.stats.gradients += 1;
        self.stats.residual = self.rms(&self.g);
        if first {
            self.stats.first_residual = self.stats.residual;
            self.first_scale();
        }
        let mut d = std::mem::take(&mut self.d);
        let mut scale = self.scale;
        if descent {
            self.descend(&mut d, first);
        } else {
            let mut feat = std::mem::take(&mut self.feat);
            self.features(&mut feat);
            let s = &self.sheet;
            let l = net.forward(
                &feat,
                &s.start,
                &s.nbr,
                &s.free,
                &mut self.scratch,
                &mut self.dir,
            );
            self.feat = feat;
            scale = self.next_scale(l);
            for (d, v) in d.iter_mut().zip(self.dir.as_chunks::<3>().0) {
                *d = Vec3::new(v[0], v[1], v[2]) * scale;
                if !d.is_finite() {
                    *d = Vec3::ZERO;
                }
            }
        }
        let size = |d: &[Vec3], free: &[bool]| -> f64 {
            d.iter()
                .zip(free)
                .filter(|(_, f)| **f)
                .map(|(d, _)| d.length_squared() as f64)
                .sum()
        };
        let asked = size(&d, &self.sheet.free);
        for i in 0..d.len() {
            if !self.sheet.free[i] {
                d[i] = self.y[i] - self.x[i];
            }
        }
        self.cut(&mut d);
        let got = size(&d, &self.sheet.free);
        if asked > 0.0 {
            // truncation shortened the step the network thought it took
            let ratio = (got / asked).sqrt() as f32;
            if ratio < 0.999 {
                scale *= ratio.clamp(0.1, 1.0);
                if descent {
                    self.cg.gz = 0.0;
                }
            }
        }
        self.advance(d, scale.max(1e-10));
    }

    /// Polak–Ribière conjugate gradient on the curvature-scaled gradient,
    /// with the step length from the slope's change along the direction.
    fn descend(&mut self, d: &mut [Vec3], first: bool) {
        let n = d.len();
        let mut cg = std::mem::take(&mut self.cg);
        if first || cg.p.len() != n {
            cg.p = vec![Vec3::ZERO; n];
            cg.last_g = vec![Vec3::ZERO; n];
            cg.gz = 0.0;
        }
        cg.z.clear();
        cg.z.extend(self.g.iter().zip(&cg.diag).map(|(g, c)| *g / c.max(1e-20)));
        let dot =
            |a: &[Vec3], b: &[Vec3]| a.iter().zip(b).map(|(a, b)| a.dot(*b) as f64).sum::<f64>();
        let gz = dot(&self.g, &cg.z);
        let beta = if cg.gz > 0.0 {
            ((gz - dot(&cg.last_g, &cg.z)) / cg.gz).max(0.0) as f32
        } else {
            0.0
        };
        for i in 0..n {
            cg.p[i] = cg.p[i] * beta - cg.z[i];
        }
        let mut slope = dot(&self.g, &cg.p);
        if slope >= 0.0 {
            for i in 0..n {
                cg.p[i] = -cg.z[i];
            }
            slope = -gz;
        }
        cg.last_g.copy_from_slice(&self.g);
        cg.gz = gz;
        let try_at = 0.3f32;
        cg.trial.clear();
        cg.trial
            .extend(self.x.iter().zip(&cg.p).map(|(x, p)| *x + *p * try_at));
        self.gradient(&cg.trial, &mut cg.trial_g, None);
        self.stats.gradients += 1;
        let bend = (dot(&cg.trial_g, &cg.p) - slope) / try_at as f64;
        let a = if bend > 0.0 {
            (-slope / bend).min(200.0) as f32
        } else {
            try_at
        };
        for i in 0..n {
            d[i] = cg.p[i] * a;
        }
        self.cg = cg;
    }
}

/// The colliders that count, over the part `t0..t1` of a step.
pub(crate) fn obstacles(
    colliders: &[Collider],
    fabric: &Fabric,
    t0: f32,
    t1: f32,
    out: &mut Vec<Obstacle>,
) {
    out.clear();
    out.extend(colliders.iter().filter(|c| c.enabled).map(|c| Obstacle {
        shape: c.shape,
        from: c.last_pose.lerp(&c.pose, t0),
        to: c.last_pose.lerp(&c.pose, t1),
        friction: (fabric.friction * c.friction).sqrt(),
    }));
}
