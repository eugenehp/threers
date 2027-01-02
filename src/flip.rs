//! A liquid on a grid, carried by particles: FLIP and APIC.
//!
//! Particles carry the liquid and its motion; a grid makes it
//! incompressible. Each step the particles' velocities go to the faces of
//! the grid's cells, gravity is added, the pressure that keeps as much
//! liquid going into each cell as comes out is solved for and taken off,
//! and the particles take the result back and move with it. The grid sees
//! the whole body of liquid at once, which is what the particle solver in
//! [`crate::liquid`] cannot: a deep tank is as stiff as a shallow one, a wave
//! crosses it in the time it should, and a hundred thousand particles cost
//! what the grid costs.
//!
//! How velocities pass between particles and grid is the [`Transfer`]:
//! [`Transfer::Apic`] (Jiang et al., *The Affine Particle-In-Cell Method*,
//! 2015) gives each particle the local spin and shear of the flow as well as
//! its velocity, which keeps vortices without the noise; [`Transfer::Flip`]
//! (Zhu and Bridson, *Animating Sand as a Fluid*, 2005) gives back only the
//! grid's change, livelier and noisier, blended with plain PIC.
//!
//! The pressure is solved by the multigrid-preconditioned conjugate
//! gradients the gas solver uses ([`crate::fire`]); the surface to draw is
//! the particles splatted to a grid and meshed by
//! [`crate::sculpt::surface_nets`], or a density grid for a `.vdb`.
//!
//! The box is closed: its six sides are walls. Lengths, times and gravity
//! are in the caller's units, as long as they agree.
//!
//! ```
//! use threers::flip::{FlipLiquid, FlipOptions};
//! use threers::math::Vector3;
//!
//! // A column of water at one end of a tank, let go.
//! let mut tank = FlipLiquid::new(
//!     Vector3::new(0.0, 0.0, 0.0),
//!     Vector3::new(1.0, 0.5, 0.25),
//!     0.05,
//!     FlipOptions::default(),
//! );
//! tank.fill(&|p: Vector3| (p.x - 0.3).max(p.y - 0.4));
//! let before = tank.count();
//! for _ in 0..10 {
//!     tank.step(1.0 / 60.0);
//! }
//! assert_eq!(tank.count(), before);
//! // It has started to run along the floor.
//! assert!(tank.positions().iter().any(|p| p.x > 0.35));
//! ```

use crate::fire::{solve, Level, AIR, LIQUID, SOLID};
use crate::loaders::vdb::{VdbFile, VdbGrid, VdbVectorGrid};
use crate::math::{Matrix4, Quaternion, Vector3};
use crate::sculpt::{surface_nets, NetMesh};

mod whitewater;
pub use whitewater::{WhiteKind, Whitewater, WhitewaterOptions};

/// How velocities pass between the particles and the grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Transfer {
    /// Each particle carries the flow's local gradient with its velocity.
    Apic,
    /// Particles take the grid's *change* in velocity, blended with the
    /// grid's velocity itself: `Flip(1.0)` is pure FLIP, `Flip(0.0)` pure
    /// PIC, and 0.95 or so the usual compromise.
    Flip(f32),
}

/// How a liquid moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlipOptions {
    pub gravity: Vector3,
    pub transfer: Transfer,
    /// Particles along each side of a cell where liquid is put: 2 gives 8 a
    /// cell.
    pub per_side: usize,
    /// How far, in cells, the fastest particle may go in one step of the
    /// solver; a frame is cut into as many steps as that takes.
    pub cfl: f32,
    /// The most steps one [`FlipLiquid::step`] is cut into.
    pub max_substeps: usize,
    /// How hard the liquid is held to its volume: the share of a cell's
    /// excess of particles let out in one step, and of a lack inside the
    /// liquid drawn in. Without it liquid that has splashed lands thin and
    /// stays thin, and the pool grows. 0 turns it off.
    pub volume_stiffness: f32,
    /// How thick the liquid is: its kinematic viscosity, in the caller's
    /// length² over time — about 1e-6 m²/s for water, which is as good as
    /// 0, 1e-3 for oil, 1e-2 and up for honey. A thick liquid also sticks
    /// to the walls and to solids. Solved implicitly, so any value is
    /// stable; each part of the velocity is smoothed on its own, which
    /// thickens and damps as it should but does not make a stream of honey
    /// coil.
    pub viscosity: f32,
}

impl Default for FlipOptions {
    fn default() -> Self {
        FlipOptions {
            gravity: Vector3::new(0.0, -9.81, 0.0),
            transfer: Transfer::Apic,
            per_side: 2,
            cfl: 1.0,
            max_substeps: 8,
            volume_stiffness: 0.25,
            viscosity: 0.0,
        }
    }
}

/// Values at the points of a box of `n` of them, x fastest.
#[derive(Debug, Clone, PartialEq)]
struct Field {
    n: [usize; 3],
    of: Vec<f32>,
}

impl Field {
    fn new(n: [usize; 3]) -> Field {
        Field {
            n,
            of: vec![0.0; n[0] * n[1] * n[2]],
        }
    }

    fn id(&self, c: [usize; 3]) -> usize {
        (c[2] * self.n[1] + c[1]) * self.n[0] + c[0]
    }

    /// The eight points round `g` (in units of the spacing, from the first
    /// point), how much of each, and how that changes as `g` moves. Past
    /// the edge, the edge's value goes on.
    fn stencil(&self, g: [f32; 3]) -> ([usize; 8], [f32; 8], [[f32; 3]; 8]) {
        let mut base = [0usize; 3];
        let mut next = [0usize; 3];
        let mut f = [0.0f32; 3];
        for a in 0..3 {
            let top = (self.n[a] - 1) as f32;
            let x = g[a].clamp(0.0, top);
            let b = x.floor().min((top - 1.0).max(0.0));
            base[a] = b as usize;
            next[a] = (base[a] + 1).min(self.n[a] - 1);
            f[a] = x - b;
        }
        let mut ids = [0; 8];
        let mut w = [0.0; 8];
        let mut dw = [[0.0; 3]; 8];
        for k in 0..8 {
            let bit = [k & 1, (k >> 1) & 1, (k >> 2) & 1];
            let c = [0, 1, 2].map(|a| if bit[a] == 1 { next[a] } else { base[a] });
            let s = [0, 1, 2].map(|a| if bit[a] == 1 { f[a] } else { 1.0 - f[a] });
            let d = [0, 1, 2].map(|a| if bit[a] == 1 { 1.0 } else { -1.0 });
            ids[k] = self.id(c);
            w[k] = s[0] * s[1] * s[2];
            dw[k] = [d[0] * s[1] * s[2], s[0] * d[1] * s[2], s[0] * s[1] * d[2]];
        }
        (ids, w, dw)
    }

    fn at(&self, g: [f32; 3]) -> f32 {
        let (ids, w, _) = self.stencil(g);
        (0..8).map(|k| w[k] * self.of[ids[k]]).sum()
    }
}

/// A box of liquid.
#[derive(Debug, Clone)]
pub struct FlipLiquid {
    pub options: FlipOptions,
    lo: Vector3,
    cell: f32,
    n: [usize; 3],
    x: Vec<Vector3>,
    v: Vec<Vector3>,
    /// For each particle, how each part of its velocity changes across it
    /// (APIC).
    c: Vec<[Vector3; 3]>,
    /// Across the walls between cells: each has one more along its own way.
    speed: [Field; 3],
    /// What each cell is: air, liquid or solid.
    kinds: Vec<u8>,
    /// How many particles each cell holds.
    held: Vec<u32>,
    /// How full each cell is, 1 being as full as liquid is put: the
    /// particles shared out among the cells round each.
    full: Field,
    /// The distance to the nearest solid at the cells' corners, negative
    /// inside one.
    wall: Field,
    blocked: bool,
    pressure: Vec<f32>,
    steps: u64,
}

impl FlipLiquid {
    /// An empty tank from `lo` to `hi`, in cells of `cell`.
    ///
    /// # Panics
    /// If the box or the cells have no size, or there are over 2²⁸ of them.
    pub fn new(lo: Vector3, hi: Vector3, cell: f32, options: FlipOptions) -> FlipLiquid {
        let size = (hi - lo).to_array();
        assert!(
            cell > 0.0 && size.iter().all(|s| *s > 0.0),
            "a liquid needs a box with some size"
        );
        let n = size.map(|s| ((s / cell).round() as usize).max(2));
        assert!(
            n.iter().map(|&n| n as f64).product::<f64>() < f64::from(1 << 28),
            "too many cells: {n:?}"
        );
        let along = |a: usize| {
            let mut m = n;
            m[a] += 1;
            Field::new(m)
        };
        let mut wall = Field::new(n.map(|n| n + 1));
        wall.of.fill(f32::INFINITY);
        FlipLiquid {
            options,
            lo,
            cell,
            n,
            x: Vec::new(),
            v: Vec::new(),
            c: Vec::new(),
            speed: [along(0), along(1), along(2)],
            kinds: vec![AIR; n[0] * n[1] * n[2]],
            held: vec![0; n[0] * n[1] * n[2]],
            full: Field::new(n),
            wall,
            blocked: false,
            pressure: vec![0.0; n[0] * n[1] * n[2]],
            steps: 0,
        }
    }

    /// How many cells it has along each side.
    pub fn cells(&self) -> [usize; 3] {
        self.n
    }

    /// The size of a cell.
    pub fn cell(&self) -> f32 {
        self.cell
    }

    /// The corners of the tank.
    pub fn bounds(&self) -> (Vector3, Vector3) {
        let n = self.n.map(|n| n as f32 * self.cell);
        (self.lo, self.lo + Vector3::new(n[0], n[1], n[2]))
    }

    pub fn count(&self) -> usize {
        self.x.len()
    }

    pub fn positions(&self) -> &[Vector3] {
        &self.x
    }

    pub fn velocities(&self) -> &[Vector3] {
        &self.v
    }

    /// The volume one particle stands for.
    pub fn particle_volume(&self) -> f32 {
        self.cell.powi(3) / (self.options.per_side.max(1) as f32).powi(3)
    }

    /// The liquid's volume: what its particles stand for.
    pub fn volume(&self) -> f32 {
        self.x.len() as f32 * self.particle_volume()
    }

    fn cell_id(&self, c: [usize; 3]) -> usize {
        (c[2] * self.n[1] + c[1]) * self.n[0] + c[0]
    }

    /// `p` in cells from the tank's corner.
    fn grid(&self, p: Vector3) -> [f32; 3] {
        ((p - self.lo) * (1.0 / self.cell)).to_array()
    }

    /// The cell `p` is in.
    fn cell_of(&self, p: Vector3) -> [usize; 3] {
        let g = self.grid(p);
        [0, 1, 2].map(|a| (g[a].max(0.0) as usize).min(self.n[a] - 1))
    }

    /// Makes a solid of where a distance is below 0. Liquid goes round it;
    /// what was inside is moved out.
    pub fn block(&mut self, shape: &dyn Fn(Vector3) -> f32) {
        let m = self.wall.n;
        for i in 0..self.wall.of.len() {
            let c = [i % m[0], i / m[0] % m[1], i / (m[0] * m[1])];
            let p = self.lo + Vector3::new(c[0] as f32, c[1] as f32, c[2] as f32) * self.cell;
            let d = shape(p);
            if d.is_finite() || d == f32::NEG_INFINITY {
                self.wall.of[i] = self.wall.of[i].min(d);
            }
        }
        self.blocked = true;
        for i in 0..self.x.len() {
            self.x[i] = self.outside(self.x[i]);
        }
    }

    /// Whether the middle of a cell is inside a solid.
    fn solid_cell(&self, c: [usize; 3]) -> bool {
        self.blocked
            && self
                .wall
                .at([c[0] as f32 + 0.5, c[1] as f32 + 0.5, c[2] as f32 + 0.5])
                < 0.0
    }

    /// `p` moved out of the solids and into the tank.
    fn outside(&self, mut p: Vector3) -> Vector3 {
        let h = self.cell;
        if self.blocked {
            for _ in 0..2 {
                let g = self.grid(p);
                let (ids, w, dw) = self.wall.stencil(g);
                let mut d = 0.0;
                let mut grad = [0.0f32; 3];
                let mut known = true;
                for k in 0..8 {
                    let f = self.wall.of[ids[k]];
                    if !f.is_finite() {
                        known = false;
                        break;
                    }
                    d += w[k] * f;
                    for a in 0..3 {
                        grad[a] += dw[k][a] * f;
                    }
                }
                if !known || d >= 0.0 {
                    break;
                }
                let dir = Vector3::new(grad[0], grad[1], grad[2]);
                let len = dir.length();
                if len < 1e-6 {
                    break;
                }
                // A little past the surface, so it is not inside again at
                // once.
                p = p + dir * ((0.02 * h - d) / len);
            }
        }
        let (lo, hi) = self.bounds();
        let e = 1e-3 * h;
        Vector3::new(
            p.x.clamp(lo.x + e, hi.x - e),
            p.y.clamp(lo.y + e, hi.y - e),
            p.z.clamp(lo.z + e, hi.z - e),
        )
    }

    /// Puts liquid, at rest, where a distance is below 0 — in the cells not
    /// yet full. Returns how many particles that was.
    pub fn fill(&mut self, shape: &dyn Fn(Vector3) -> f32) -> usize {
        self.pour(shape, Vector3::ZERO)
    }

    /// Puts liquid moving at `velocity` where a distance is below 0, in the
    /// cells that have room for it: call it every step for a stream.
    /// Returns how many particles that was.
    pub fn pour(&mut self, shape: &dyn Fn(Vector3) -> f32, velocity: Vector3) -> usize {
        let side = self.options.per_side.max(1);
        let full = (side * side * side) as u32;
        let mut held = vec![0u32; self.kinds.len()];
        for p in &self.x {
            held[self.cell_id(self.cell_of(*p))] += 1;
        }
        let before = self.x.len();
        let [w, h, _] = self.n;
        let step = self.cell / side as f32;
        for i in 0..held.len() {
            // A cell with anything in it is left as it is: the liquid there
            // is already as dense as it should be, or will be.
            if held[i] * 2 >= full {
                continue;
            }
            let c = [i % w, i / w % h, i / (w * h)];
            if self.solid_cell(c) {
                continue;
            }
            let corner = self.lo + Vector3::new(c[0] as f32, c[1] as f32, c[2] as f32) * self.cell;
            for s in 0..side * side * side {
                let sub = [s % side, s / side % side, s / (side * side)];
                // Jittered, the same way every run.
                let mut r = hash(i as u64 ^ (self.steps << 32), s as u64);
                let mut next = || {
                    r = r
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((r >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.6
                };
                let p = corner
                    + Vector3::new(
                        (sub[0] as f32 + 0.5 + next()) * step,
                        (sub[1] as f32 + 0.5 + next()) * step,
                        (sub[2] as f32 + 0.5 + next()) * step,
                    );
                if shape(p) < 0.0 && !(self.blocked && self.wall.at(self.grid(p)) < 0.0) {
                    self.x.push(p);
                    self.v.push(velocity);
                    self.c.push([Vector3::ZERO; 3]);
                }
            }
        }
        self.x.len() - before
    }

    /// Takes out the liquid where a distance is below 0: a drain. Returns
    /// how many particles went.
    pub fn remove(&mut self, shape: &dyn Fn(Vector3) -> f32) -> usize {
        let before = self.x.len();
        let keep: Vec<bool> = self.x.iter().map(|p| !(shape(*p) < 0.0)).collect();
        let mut k = keep.iter();
        self.x.retain(|_| *k.next().unwrap());
        let mut k = keep.iter();
        self.v.retain(|_| *k.next().unwrap());
        let mut k = keep.iter();
        self.c.retain(|_| *k.next().unwrap());
        before - self.x.len()
    }

    /// Adds `dv` to the velocity of every particle `within` says to: a
    /// push, a stir.
    pub fn push(&mut self, within: &dyn Fn(Vector3) -> bool, dv: Vector3) {
        for (p, v) in self.x.iter().zip(&mut self.v) {
            if within(*p) {
                *v = *v + dv;
            }
        }
    }

    /// The fastest particle.
    pub fn fastest(&self) -> f32 {
        self.v.iter().map(|v| v.length()).fold(0.0, f32::max)
    }

    /// Moves the liquid on by `dt`, in as many steps as its speed asks for.
    pub fn step(&mut self, dt: f32) {
        if !(dt > 0.0) || !dt.is_finite() {
            return;
        }
        let mut left = dt;
        let most = self.options.max_substeps.max(1);
        for k in 0..most {
            // Gravity will have added to the fastest by the step's end.
            let speed = self.fastest() + self.options.gravity.length() * left;
            let mut h = left;
            let reach = self.options.cfl.max(0.1) * self.cell;
            if speed * h > reach && k + 1 < most {
                h = (reach / speed).max(left / (most - k) as f32);
            }
            self.substep(h.min(left));
            left -= h;
            if left <= 1e-6 * dt {
                break;
            }
        }
    }

    fn substep(&mut self, dt: f32) {
        self.steps += 1;
        if self.x.is_empty() {
            return;
        }
        let got = self.to_grid();
        self.mark();
        let before = match self.options.transfer {
            Transfer::Flip(_) => Some(self.speed.clone()),
            Transfer::Apic => None,
        };
        let g = self.options.gravity.to_array();
        for a in 0..3 {
            for (s, have) in self.speed[a].of.iter_mut().zip(&got[a]) {
                if *have {
                    *s += g[a] * dt;
                }
            }
        }
        self.shut_walls();
        if self.options.viscosity > 0.0 {
            self.thicken(dt, &got);
        }
        let known = self.project(dt, got);
        self.spread(known);
        self.shut_walls();
        self.to_particles(before.as_ref());
        self.advect(dt);
    }

    /// Where the faces across `a` are, in units of the cell, relative to
    /// the first.
    fn face_coords(&self, a: usize, p: Vector3) -> [f32; 3] {
        let mut g = self.grid(p);
        for (b, x) in g.iter_mut().enumerate() {
            if b != a {
                *x -= 0.5;
            }
        }
        g
    }

    /// The particles' velocities onto the faces; which faces got any.
    fn to_grid(&mut self) -> [Vec<bool>; 3] {
        let apic = self.options.transfer == Transfer::Apic;
        let mut got = [Vec::new(), Vec::new(), Vec::new()];
        for a in 0..3 {
            let mut sum = vec![0.0f32; self.speed[a].of.len()];
            let mut weight = vec![0.0f32; sum.len()];
            let m = self.speed[a].n;
            for i in 0..self.x.len() {
                let g = self.face_coords(a, self.x[i]);
                let (ids, w, _) = self.speed[a].stencil(g);
                let v = self.v[i].to_array()[a];
                for k in 0..8 {
                    if w[k] <= 0.0 {
                        continue;
                    }
                    let mut val = v;
                    if apic {
                        // The face's place, from the particle's.
                        let id = ids[k];
                        let c = [id % m[0], id / m[0] % m[1], id / (m[0] * m[1])];
                        let d = Vector3::new(
                            c[0] as f32 - g[0],
                            c[1] as f32 - g[1],
                            c[2] as f32 - g[2],
                        ) * self.cell;
                        val += self.c[i][a].dot(d);
                    }
                    sum[ids[k]] += w[k] * val;
                    weight[ids[k]] += w[k];
                }
            }
            got[a] = weight.iter().map(|w| *w > 1e-6).collect();
            for (i, s) in self.speed[a].of.iter_mut().enumerate() {
                *s = if got[a][i] { sum[i] / weight[i] } else { 0.0 };
            }
        }
        got
    }

    /// Which cells hold liquid.
    fn mark(&mut self) {
        let [w, h, _] = self.n;
        self.held.fill(0);
        self.full.of.fill(0.0);
        let each = 1.0 / (self.options.per_side.max(1) as f32).powi(3);
        for p in &self.x {
            let id = self.cell_id(self.cell_of(*p));
            self.held[id] += 1;
            // From the cells' middles.
            let g = self.grid(*p).map(|g| g - 0.5);
            let (ids, w, _) = self.full.stencil(g);
            for k in 0..8 {
                self.full.of[ids[k]] += w[k] * each;
            }
        }
        for i in 0..self.kinds.len() {
            let c = [i % w, i / w % h, i / (w * h)];
            self.kinds[i] = if self.solid_cell(c) {
                SOLID
            } else if self.held[i] > 0 {
                LIQUID
            } else {
                AIR
            };
        }
    }

    /// Whether the face at `c` across `a` is in a wall of the tank or of a
    /// solid.
    fn shut(&self, a: usize, c: [usize; 3]) -> bool {
        let mut low = c;
        low[a] = low[a].wrapping_sub(1);
        c[a] == 0
            || c[a] == self.n[a]
            || self.kinds[self.cell_id(low)] == SOLID
            || self.kinds[self.cell_id(c)] == SOLID
    }

    /// Nothing crosses a wall of the tank or of a solid.
    fn shut_walls(&mut self) {
        for a in 0..3 {
            let m = self.speed[a].n;
            for i in 0..self.speed[a].of.len() {
                let c = [i % m[0], i / m[0] % m[1], i / (m[0] * m[1])];
                if self.shut(a, c) {
                    self.speed[a].of[i] = 0.0;
                }
            }
        }
    }

    /// Viscosity: each part of the velocity spread among the faces that
    /// have liquid (`got`), as the heat equation spreads heat, over `dt` —
    /// implicitly, by conjugate gradients, so a thick liquid and a long
    /// step are as stable as any. Walls and solids hold the liquid still
    /// where it touches them; the open surface does not pull on it.
    fn thicken(&mut self, dt: f32, got: &[Vec<bool>; 3]) {
        let k = self.options.viscosity * dt / (self.cell * self.cell);
        if !(k > 0.0) || !k.is_finite() {
            return;
        }
        for a in 0..3 {
            let m = self.speed[a].n;
            let strides = [1, m[0], m[0] * m[1]];
            let len = self.speed[a].of.len();
            // What each face is: 0 out of the liquid, 1 free, 2 held still.
            let mut kind = vec![0u8; len];
            for (i, kind) in kind.iter_mut().enumerate() {
                let c = [i % m[0], i / m[0] % m[1], i / (m[0] * m[1])];
                *kind = if self.shut(a, c) {
                    2
                } else {
                    u8::from(got[a][i])
                };
            }
            // (1 + k·Σ) x − k·Σ x_next, over the six faces next to each.
            let apply = |x: &[f32], out: &mut [f32]| {
                for i in 0..len {
                    if kind[i] != 1 {
                        out[i] = 0.0;
                        continue;
                    }
                    let c = [i % m[0], i / m[0] % m[1], i / (m[0] * m[1])];
                    let mut sum = x[i];
                    for b in 0..3 {
                        for up in [false, true] {
                            if up && c[b] + 1 == m[b] || !up && c[b] == 0 {
                                // A wall of the tank alongside, half a cell
                                // off: still there, so the other way beyond.
                                sum += 2.0 * k * x[i];
                                continue;
                            }
                            let j = if up { i + strides[b] } else { i - strides[b] };
                            match kind[j] {
                                1 => sum += k * (x[i] - x[j]),
                                2 => sum += k * x[i],
                                _ => {}
                            }
                        }
                    }
                    out[i] = sum;
                }
            };
            let dot = |p: &[f32], q: &[f32]| -> f64 {
                p.iter()
                    .zip(q)
                    .map(|(p, q)| f64::from(*p) * f64::from(*q))
                    .sum()
            };
            let mut x: Vec<f32> = (0..len)
                .map(|i| {
                    if kind[i] == 1 {
                        self.speed[a].of[i]
                    } else {
                        0.0
                    }
                })
                .collect();
            let b = x.clone();
            let mut ax = vec![0.0f32; len];
            apply(&x, &mut ax);
            let mut r: Vec<f32> = b.iter().zip(&ax).map(|(b, ax)| b - ax).collect();
            let mut d = r.clone();
            let mut rr = dot(&r, &r);
            let stop = dot(&b, &b) * 1e-12;
            for _ in 0..400 {
                if rr <= stop || rr == 0.0 {
                    break;
                }
                apply(&d, &mut ax);
                let dad = dot(&d, &ax);
                if !(dad > 0.0) {
                    break;
                }
                let alpha = (rr / dad) as f32;
                for i in 0..len {
                    x[i] += alpha * d[i];
                    r[i] -= alpha * ax[i];
                }
                let next = dot(&r, &r);
                let beta = (next / rr) as f32;
                rr = next;
                for i in 0..len {
                    d[i] = r[i] + beta * d[i];
                }
            }
            for i in 0..len {
                if kind[i] == 1 && x[i].is_finite() {
                    self.speed[a].of[i] = x[i];
                }
            }
        }
    }

    /// Takes the pressure off, so that no more liquid goes into a cell than
    /// comes out. Returns the faces whose speed is now known: those of the
    /// cells with liquid, and those the particles gave one.
    fn project(&mut self, dt: f32, mut known: [Vec<bool>; 3]) -> [Vec<bool>; 3] {
        let levels = Level::liquid(self.n, &self.kinds);
        let [w, h, _] = self.n;
        let stiff = self.options.volume_stiffness.clamp(0.0, 1.0);
        let mut b = vec![0.0f32; self.kinds.len()];
        for (i, out) in b.iter_mut().enumerate() {
            if self.kinds[i] != LIQUID {
                self.pressure[i] = 0.0;
                continue;
            }
            let c = [i % w, i / w % h, i / (w * h)];
            let mut flow = 0.0;
            for a in 0..3 {
                let mut d = c;
                d[a] += 1;
                let s = &self.speed[a];
                flow += s.of[s.id(d)] - s.of[s.id(c)];
            }
            // A cell over-full of particles lets some out. One short of
            // them draws more in, if it is inside the liquid: at the surface
            // a cell is part air, as it should be.
            let mut inside = true;
            for a in 0..3 {
                let (mut l, mut r) = (c, c);
                l[a] = l[a].wrapping_sub(1);
                r[a] += 1;
                inside &= c[a] == 0 || self.kinds[self.cell_id(l)] != AIR;
                inside &= r[a] == self.n[a] || self.kinds[self.cell_id(r)] != AIR;
            }
            let least = if inside { -0.5 } else { 0.0 };
            let over = (self.full.of[i] - 1.0).clamp(least, 1.0);
            *out = stiff * over * self.cell / dt - flow;
        }
        solve(&levels, &b, &mut self.pressure);
        for a in 0..3 {
            let m = self.speed[a].n;
            for i in 0..self.speed[a].of.len() {
                let c = [i % m[0], i / m[0] % m[1], i / (m[0] * m[1])];
                if c[a] == 0 || c[a] == self.n[a] {
                    continue;
                }
                let mut l = c;
                l[a] -= 1;
                let (low, high) = (self.cell_id(l), self.cell_id(c));
                let (kl, kh) = (self.kinds[low], self.kinds[high]);
                if kl == SOLID || kh == SOLID || kl != LIQUID && kh != LIQUID {
                    continue;
                }
                self.speed[a].of[i] -= self.pressure[high] - self.pressure[low];
                known[a][i] = true;
            }
        }
        known
    }

    /// Gives the faces out in the air the speed of the liquid next to them,
    /// a few cells out: a particle at the surface reads them.
    fn spread(&mut self, mut known: [Vec<bool>; 3]) {
        let layers = (self.options.cfl.ceil() as usize + 2).max(2);
        for a in 0..3 {
            let m = self.speed[a].n;
            let plane = m[0] * m[1];
            for _ in 0..layers {
                let mut new: Vec<(usize, f32)> = Vec::new();
                for i in 0..known[a].len() {
                    if known[a][i] {
                        continue;
                    }
                    let c = [i % m[0], i / m[0] % m[1], i / plane];
                    let (mut sum, mut count) = (0.0, 0);
                    let mut see = |j: usize| {
                        if known[a][j] {
                            sum += self.speed[a].of[j];
                            count += 1;
                        }
                    };
                    if c[0] > 0 {
                        see(i - 1);
                    }
                    if c[0] + 1 < m[0] {
                        see(i + 1);
                    }
                    if c[1] > 0 {
                        see(i - m[0]);
                    }
                    if c[1] + 1 < m[1] {
                        see(i + m[0]);
                    }
                    if c[2] > 0 {
                        see(i - plane);
                    }
                    if c[2] + 1 < m[2] {
                        see(i + plane);
                    }
                    if count > 0 {
                        new.push((i, sum / count as f32));
                    }
                }
                if new.is_empty() {
                    break;
                }
                for (i, v) in new {
                    self.speed[a].of[i] = v;
                    known[a][i] = true;
                }
            }
        }
    }

    /// The grid's velocity at `p`.
    pub fn velocity_at(&self, p: Vector3) -> Vector3 {
        let v = [0, 1, 2].map(|a| self.speed[a].at(self.face_coords(a, p)));
        Vector3::new(v[0], v[1], v[2])
    }

    /// The grid's velocities back to the particles.
    fn to_particles(&mut self, before: Option<&[Field; 3]>) {
        let flip = match self.options.transfer {
            Transfer::Flip(f) => f.clamp(0.0, 1.0),
            Transfer::Apic => 0.0,
        };
        for i in 0..self.x.len() {
            let mut v = [0.0f32; 3];
            for a in 0..3 {
                let g = self.face_coords(a, self.x[i]);
                let (ids, w, dw) = self.speed[a].stencil(g);
                let mut now = 0.0;
                let mut was = 0.0;
                let mut grad = [0.0f32; 3];
                for k in 0..8 {
                    let s = self.speed[a].of[ids[k]];
                    now += w[k] * s;
                    for (b, d) in grad.iter_mut().enumerate() {
                        *d += dw[k][b] * s;
                    }
                    if let Some(old) = before {
                        was += w[k] * old[a].of[ids[k]];
                    }
                }
                v[a] = match before {
                    Some(_) => {
                        let mine = self.v[i].to_array()[a];
                        flip * (mine + now - was) + (1.0 - flip) * now
                    }
                    None => now,
                };
                self.c[i][a] = Vector3::new(grad[0], grad[1], grad[2]) * (1.0 / self.cell);
            }
            self.v[i] = Vector3::new(v[0], v[1], v[2]);
        }
    }

    /// Moves the particles with the flow, by the midpoint rule, and keeps
    /// them out of the solids.
    fn advect(&mut self, dt: f32) {
        for i in 0..self.x.len() {
            let p = self.x[i];
            let mid = self.outside(p + self.velocity_at(p) * (0.5 * dt));
            let to = self.outside(p + self.velocity_at(mid) * dt);
            self.x[i] = to;
            // A particle stopped by a wall does not keep going into it.
            let (lo, hi) = self.bounds();
            let e = 2e-3 * self.cell;
            let mut v = self.v[i].to_array();
            let (t, l, h) = (to.to_array(), lo.to_array(), hi.to_array());
            for a in 0..3 {
                if t[a] <= l[a] + e && v[a] < 0.0 || t[a] >= h[a] - e && v[a] > 0.0 {
                    v[a] = 0.0;
                }
            }
            self.v[i] = Vector3::new(v[0], v[1], v[2]);
        }
    }

    /// How full of liquid each point of a grid is — 1 deep inside it: the
    /// particles, each spread over a cell's width. `dims` points from
    /// `origin`, `spacing` apart, x fastest.
    pub fn density_field(&self, origin: Vector3, spacing: f32, dims: [usize; 3]) -> Vec<f32> {
        let mut f = vec![0.0f32; dims[0] * dims[1] * dims[2]];
        // Each particle a ball of this radius, its weight falling to nothing
        // at the edge; scaled so a full cell comes to 1.
        let r = self.cell;
        let reach = (r / spacing).ceil() as i64;
        // The kernel (1 - d²/r²)³ over all space is 64πr³/315.
        let unit = self.particle_volume() / (64.0 * std::f32::consts::PI * r.powi(3) / 315.0);
        for q in &self.x {
            let g = (*q - origin) * (1.0 / spacing);
            let at = [g.x.round() as i64, g.y.round() as i64, g.z.round() as i64];
            for k in (at[2] - reach).max(0)..=(at[2] + reach).min(dims[2] as i64 - 1) {
                for j in (at[1] - reach).max(0)..=(at[1] + reach).min(dims[1] as i64 - 1) {
                    for i in (at[0] - reach).max(0)..=(at[0] + reach).min(dims[0] as i64 - 1) {
                        let pt = origin + Vector3::new(i as f32, j as f32, k as f32) * spacing;
                        let d2 = (pt - *q).length_sq() / (r * r);
                        if d2 < 1.0 {
                            let w = (1.0 - d2).powi(3);
                            f[(k as usize * dims[1] + j as usize) * dims[0] + i as usize] +=
                                w * unit;
                        }
                    }
                }
            }
        }
        f
    }

    /// The liquid's surface: where the tank is half full of it, meshed on a
    /// grid `detail` times as fine as the solver's.
    pub fn mesh(&self, detail: usize) -> NetMesh {
        self.mesh_at(detail, 0.5)
    }

    /// The surface where the tank is `level` full of liquid (lower shows
    /// the spray and thin sheets the half-full surface misses).
    pub fn mesh_at(&self, detail: usize, level: f32) -> NetMesh {
        let detail = detail.clamp(1, 8);
        let spacing = self.cell / detail as f32;
        // A point beyond each side, so the surface closes at the walls.
        let dims = self.n.map(|n| n * detail + 3);
        let origin = self.lo - Vector3::new(spacing, spacing, spacing);
        let mut field = self.density_field(origin, spacing, dims);
        for (i, f) in field.iter_mut().enumerate() {
            let c = [i % dims[0], i / dims[0] % dims[1], i / (dims[0] * dims[1])];
            if (0..3).any(|a| c[a] == 0 || c[a] + 1 == dims[a]) {
                *f = 0.0;
            }
        }
        surface_nets(&field, dims, origin, spacing, level)
    }

    /// The liquid as a `.vdb` file: how full each cell is (`density`, a fog
    /// volume) and how it moves (`vel`).
    pub fn vdb(&self) -> VdbFile {
        let n = self.n;
        let dims = n.map(|n| n as u32);
        let h = self.cell;
        let first = self.lo + Vector3::new(h, h, h) * 0.5;
        let place = Matrix4::compose(first, Quaternion::IDENTITY, Vector3::new(h, h, h));
        let density = self.density_field(first, h, n);
        let mut vel = vec![[0.0f32; 3]; density.len()];
        for (i, v) in vel.iter_mut().enumerate() {
            if density[i] > 0.0 {
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                let p = first + Vector3::new(c[0] as f32, c[1] as f32, c[2] as f32) * h;
                *v = self.velocity_at(p).to_array();
            }
        }
        VdbFile {
            grids: vec![
                VdbGrid::from_dense("density", dims, &density, [0; 3], place, 0.0)
                    .with_class("fog volume"),
            ],
            vector_grids: vec![VdbVectorGrid::from_dense(
                "vel", dims, &vel, [0; 3], place, [0.0; 3],
            )
            .with_metadata("vector_type", "contravariant relative")],
            ..Default::default()
        }
    }
}

fn hash(a: u64, b: u64) -> u64 {
    let mut x = a.wrapping_mul(0x9E3779B97F4A7C15) ^ b.wrapping_mul(0xC2B2AE3D27D4EB4F);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58476D1CE4E5B9);
    x ^ (x >> 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::new(x, y, z)
    }

    /// 16 x 16 x 4 cells: small, as these run unoptimised.
    fn tank(options: FlipOptions) -> FlipLiquid {
        FlipLiquid::new(v(0.0, 0.0, 0.0), v(1.0, 1.0, 0.25), H, options)
    }

    const H: f32 = 0.0625;

    fn centre(l: &FlipLiquid) -> Vector3 {
        l.positions().iter().fold(Vector3::ZERO, |a, p| a + *p) * (1.0 / l.count() as f32)
    }

    /// The highest point of the liquid, leaving out the topmost hundredth
    /// of the particles (spray).
    fn level(l: &FlipLiquid) -> f32 {
        let mut y: Vec<f32> = l.positions().iter().map(|p| p.y).collect();
        y.sort_by(f32::total_cmp);
        y[y.len() * 99 / 100]
    }

    #[test]
    fn filling_puts_eight_particles_in_a_cell() {
        let mut l = tank(FlipOptions::default());
        // Half the tank: 16 x 8 x 4 cells.
        assert_eq!(l.fill(&|p: Vector3| p.y - 0.5), 16 * 8 * 4 * 8);
        assert!((l.volume() - 0.125).abs() < 1e-5);
        // Full cells take no more.
        assert_eq!(l.fill(&|p: Vector3| p.y - 0.5), 0);
        // A drain takes what is in it.
        let gone = l.remove(&|p: Vector3| p.x - 0.5);
        assert_eq!(gone, 8 * 8 * 4 * 8);
        assert_eq!(l.count(), l.velocities().len());
    }

    /// Water at rest in a tank stays at rest, and as deep.
    #[test]
    fn still_water_stays_still() {
        for transfer in [Transfer::Apic, Transfer::Flip(0.95)] {
            let mut l = tank(FlipOptions {
                transfer,
                ..Default::default()
            });
            l.fill(&|p: Vector3| p.y - 0.5);
            let before = centre(&l);
            for _ in 0..40 {
                l.step(1.0 / 60.0);
            }
            let after = centre(&l);
            assert!(
                (after - before).length() < 0.01,
                "{transfer:?}: {before:?} to {after:?}"
            );
            assert!(
                (level(&l) - 0.5).abs() < 0.03,
                "{transfer:?}: {}",
                level(&l)
            );
            // A cell's width a second would be a visible creep.
            assert!(l.fastest() < 0.3, "{transfer:?}: {}", l.fastest());
        }
    }

    /// A blob in the air falls as anything does: the air does not hold it.
    #[test]
    fn a_blob_falls_freely() {
        let mut l = FlipLiquid::new(
            v(0.0, 0.0, 0.0),
            v(0.6, 1.6, 0.6),
            0.05,
            FlipOptions::default(),
        );
        l.fill(&|p: Vector3| (p - v(0.3, 1.3, 0.3)).length() - 0.15);
        let from = centre(&l);
        let (dt, steps) = (1.0 / 120.0, 36);
        for _ in 0..steps {
            l.step(dt);
        }
        let t = dt * steps as f32;
        let fell = from.y - centre(&l).y;
        let want = 0.5 * 9.81 * t * t;
        // A little more than that: each step moves it at the speed it has
        // by the step's end.
        assert!(fell >= want && fell < 1.05 * want, "{fell} against {want}");
        // And straight down.
        let c = centre(&l);
        assert!((c.x - from.x).abs() < 2e-3 && (c.z - from.z).abs() < 2e-3);
    }

    /// A column let go runs along the floor no faster than a dam-break front
    /// can (2√(gh), Ritter), ends up level, and is as much water as it was.
    #[test]
    fn a_dam_break_levels_out() {
        let mut l = tank(FlipOptions::default());
        l.fill(&|p: Vector3| (p.x - 0.25).max(p.y - 0.75));
        let n = l.count();
        let volume = 0.25 * 0.75 * 0.25;
        assert!((l.volume() - volume).abs() < 1e-4);
        let front = |l: &FlipLiquid| {
            let mut x: Vec<f32> = l.positions().iter().map(|p| p.x).collect();
            x.sort_by(f32::total_cmp);
            x[x.len() * 999 / 1000]
        };
        let limit = 2.0 * (9.81f32 * 0.75).sqrt();
        let mut last = front(&l);
        let mut fastest = 0.0f32;
        for _ in 0..12 {
            l.step(1.0 / 60.0);
            let now = front(&l);
            fastest = fastest.max((now - last) * 60.0);
            last = now;
        }
        // It has moved, and within what shallow-water theory allows.
        assert!(last > 0.45, "the front is at {last}");
        assert!(fastest < 1.1 * limit, "{fastest} against {limit}");
        assert!(fastest > 0.3 * limit, "{fastest} against {limit}");
        // Long after, it lies flat: as deep everywhere as its volume over
        // the floor.
        for _ in 0..300 {
            l.step(1.0 / 60.0);
        }
        assert_eq!(l.count(), n);
        let depth = volume / (1.0 * 0.25);
        assert!(
            (level(&l) - depth).abs() < 0.25 * depth,
            "{} against {depth}",
            level(&l)
        );
        // The cells with liquid in them hold about that volume.
        let wet = l.kinds.iter().filter(|k| **k == LIQUID).count() as f32 * H.powi(3);
        assert!(
            (wet - volume).abs() < 0.25 * volume,
            "{wet} against {volume}"
        );
        let c = centre(&l);
        assert!((c.x - 0.5).abs() < 0.05, "{c:?}");
        assert!((c.y - depth / 2.0).abs() < 0.25 * depth, "{c:?}");
    }

    /// No liquid ends up inside a solid or outside the tank.
    #[test]
    fn liquid_goes_round_solids() {
        let mut l = FlipLiquid::new(
            v(0.0, 0.0, 0.0),
            v(1.0, 1.0, 0.5),
            H,
            FlipOptions::default(),
        );
        let pillar = |p: Vector3| {
            let d = v(p.x - 0.6, 0.0, p.z - 0.25);
            d.length() - 0.12
        };
        l.block(&pillar);
        l.fill(&|p: Vector3| (p.x - 0.3).max(p.y - 0.7));
        assert!(l.positions().iter().all(|p| pillar(*p) > -0.02));
        for _ in 0..50 {
            l.step(1.0 / 60.0);
            for p in l.positions() {
                assert!(pillar(*p) > -0.03, "inside the pillar: {p:?}");
                assert!(p.x > 0.0 && p.x < 1.0 && p.y > 0.0 && p.y < 1.0 && p.z > 0.0 && p.z < 0.5);
            }
        }
        // Some of it got past on both sides.
        let past = l.positions().iter().filter(|p| p.x > 0.75).count();
        assert!(past > l.count() / 20, "{past} of {}", l.count());
    }

    /// A spinning blob in no gravity keeps its spin with APIC; with plain
    /// PIC most of it is gone.
    #[test]
    fn apic_keeps_the_spin_pic_loses() {
        let spin = |transfer: Transfer| {
            let mut l = FlipLiquid::new(
                v(0.0, 0.0, 0.0),
                v(1.0, 1.0, 1.0),
                H,
                FlipOptions {
                    gravity: Vector3::ZERO,
                    transfer,
                    ..Default::default()
                },
            );
            let mid = v(0.5, 0.5, 0.5);
            l.fill(&|p: Vector3| (p - mid).length() - 0.25);
            // About z, as a solid would turn.
            for i in 0..l.x.len() {
                let r = l.x[i] - mid;
                l.v[i] = v(-r.y, r.x, 0.0) * 2.0;
                l.c[i] = [v(0.0, -2.0, 0.0), v(2.0, 0.0, 0.0), Vector3::ZERO];
            }
            let about_z = |l: &FlipLiquid| -> f32 {
                let c = centre(l);
                l.x.iter()
                    .zip(&l.v)
                    .map(|(p, v)| (p.x - c.x) * v.y - (p.y - c.y) * v.x)
                    .sum()
            };
            let before = about_z(&l);
            for _ in 0..30 {
                l.step(1.0 / 120.0);
            }
            about_z(&l) / before
        };
        let apic = spin(Transfer::Apic);
        let pic = spin(Transfer::Flip(0.0));
        assert!(apic > 0.9 && apic < 1.05, "APIC kept {apic} of the spin");
        assert!(pic < 0.6, "PIC kept {pic} of the spin");
    }

    #[test]
    fn the_same_run_twice_is_the_same() {
        let run = || {
            let mut l = tank(FlipOptions::default());
            l.fill(&|p: Vector3| (p.x - 0.3).max(p.y - 0.6));
            for _ in 0..20 {
                l.pour(
                    &|p: Vector3| (p - v(0.8, 0.8, 0.125)).length() - 0.08,
                    v(-1.0, 0.0, 0.0),
                );
                l.step(1.0 / 60.0);
            }
            l
        };
        let (a, b) = (run(), run());
        assert!(a.count() > 0 && a.count() == b.count());
        assert_eq!(a.positions(), b.positions());
        assert_eq!(a.velocities(), b.velocities());
    }

    /// The surface mesh encloses about the liquid's volume, and the file's
    /// density adds up to it.
    #[test]
    fn the_surface_and_the_file_hold_the_liquid() {
        let mut l = FlipLiquid::new(
            v(0.0, 0.0, 0.0),
            v(0.5, 0.5, 0.5),
            0.05,
            FlipOptions::default(),
        );
        l.fill(&|p: Vector3| (p - v(0.25, 0.25, 0.25)).length() - 0.18);
        let volume = l.volume();
        let ball = 4.0 / 3.0 * std::f32::consts::PI * 0.18f32.powi(3);
        assert!(
            (volume - ball).abs() < 0.1 * ball,
            "{volume} against {ball}"
        );
        let mesh = l.mesh(2);
        assert!(mesh.triangle_count() > 100);
        // The volume inside, by the divergence theorem.
        let mut inside = 0.0;
        for t in mesh.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|k| {
                let p = mesh.positions[t[k] as usize];
                v(p[0], p[1], p[2])
            });
            inside += a.dot(b.cross(c)) / 6.0;
        }
        assert!(
            (inside.abs() - ball).abs() < 0.15 * ball,
            "{inside} against {ball}"
        );
        let file = l.vdb();
        let back = VdbFile::parse(&file.write().unwrap()).unwrap();
        let grid = back.grid("density").unwrap();
        let n = l.cells();
        let dense = grid
            .dense([0; 3], [n[0] as i32 - 1, n[1] as i32 - 1, n[2] as i32 - 1])
            .unwrap();
        let sum: f32 = dense.values.iter().sum::<f32>() * 0.05f32.powi(3);
        assert!(
            (sum - volume).abs() < 0.05 * volume,
            "{sum} against {volume}"
        );
        assert!(back.vector_grid("vel").is_some());
    }

    /// A pattern of flow that viscosity only scales dies away by exactly
    /// what the heat equation says it should in one implicit step.
    #[test]
    fn viscosity_damps_a_mode_at_the_rate_it_should() {
        let (nx, ny, nz) = (8usize, 6usize, 4usize);
        let h = 0.1;
        let mut l = FlipLiquid::new(
            v(0.0, 0.0, 0.0),
            v(nx as f32 * h, ny as f32 * h, nz as f32 * h),
            h,
            FlipOptions {
                viscosity: 0.1,
                ..FlipOptions::default()
            },
        );
        use std::f32::consts::PI;
        let m = l.speed[0].n;
        let mode = |c: [usize; 3]| {
            (PI * c[0] as f32 / nx as f32).sin()
                * (PI * (c[1] as f32 + 0.5) / ny as f32).sin()
                * (PI * (c[2] as f32 + 0.5) / nz as f32).sin()
        };
        for i in 0..l.speed[0].of.len() {
            l.speed[0].of[i] = mode([i % m[0], i / m[0] % m[1], i / (m[0] * m[1])]);
        }
        let before = l.speed[0].of.clone();
        let got = [0, 1, 2].map(|a| vec![true; l.speed[a].of.len()]);
        let dt = 0.05;
        l.thicken(dt, &got);
        let k = 0.1 * dt / (h * h);
        let lambda: f32 = [nx, ny, nz]
            .iter()
            .map(|n| 2.0 - 2.0 * (PI / *n as f32).cos())
            .sum();
        let want = 1.0 / (1.0 + k * lambda);
        assert!(want < 0.8, "{want}");
        for (now, was) in l.speed[0].of.iter().zip(&before) {
            assert!((now - was * want).abs() < 1e-4, "{now} vs {}", was * want);
        }
        // The other parts had nothing to smooth.
        assert!(l.speed[1].of.iter().all(|s| *s == 0.0));
    }

    /// Honey runs out along the floor more slowly than water, keeps its
    /// volume all the same, and falls through the air no slower.
    #[test]
    fn a_thick_liquid_runs_slowly() {
        let run = |viscosity: f32| {
            let mut l = tank(FlipOptions {
                viscosity,
                ..FlipOptions::default()
            });
            l.fill(&|p: Vector3| (p.x - 0.3).max(p.y - 0.35));
            for _ in 0..15 {
                l.step(1.0 / 60.0);
            }
            let front = l.positions().iter().map(|p| p.x).fold(0.0, f32::max);
            (front, l)
        };
        let (water, _) = run(0.0);
        let (honey, thick) = run(0.05);
        assert!(water > 0.45, "{water}");
        assert!(honey < water - 0.05, "honey {honey}, water {water}");
        assert!(honey > 0.3, "{honey}");
        assert!(thick.positions().iter().all(|p| p.x.is_finite()));

        let fall = |viscosity: f32| {
            let mut l = FlipLiquid::new(
                v(0.0, 0.0, 0.0),
                v(0.8, 1.6, 0.8),
                0.1,
                FlipOptions {
                    viscosity,
                    ..FlipOptions::default()
                },
            );
            l.fill(&|p: Vector3| (p - v(0.4, 1.2, 0.4)).length() - 0.2);
            let from = centre(&l).y;
            for _ in 0..12 {
                l.step(1.0 / 60.0);
            }
            from - centre(&l).y
        };
        let (thin, thick) = (fall(0.0), fall(0.05));
        assert!((thin - thick).abs() < 0.02 * thin, "{thin} vs {thick}");
    }

    #[test]
    fn odd_input_is_harmless() {
        let mut l = tank(FlipOptions::default());
        // Nothing in it, then steps of no length.
        l.step(1.0 / 60.0);
        l.step(0.0);
        l.step(f32::NAN);
        assert_eq!(l.mesh(1).triangle_count(), 0);
        l.fill(&|_| f32::NAN);
        assert_eq!(l.count(), 0);
        // A solid over the whole tank leaves no room.
        l.block(&|_| -1.0);
        assert_eq!(l.fill(&|_| -1.0), 0);
        l.step(1.0 / 60.0);
    }
}
