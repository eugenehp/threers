//! A liquid of particles: position-based fluids (Macklin and Müller,
//! *Position Based Fluids*, SIGGRAPH 2013) on the CPU, with emitters, sinks,
//! and a surface to draw.
//!
//! Each step moves the particles under gravity, then pushes them apart until
//! nowhere is denser than the liquid at rest — a constraint a particle,
//! solved a few times over its neighbours — so it pools, spreads and runs
//! downhill without the stiff springs of SPH, at any time step a frame
//! allows. Free surfaces are kept from clumping by only ever pushing apart
//! (the constraint is one-sided) and by the paper's artificial pressure;
//! XSPH viscosity makes it flow together as one body.
//!
//! What it runs into is the caller's: [`Liquid::step`] takes a function that,
//! given a point inside an obstacle, returns where it should be instead (the
//! nearest point outside) — so any solid works, a signed distance field, a
//! voxel grid ([`crate::sculpt::Sculpt`]), a mesh.
//!
//! Emitters pour at a rate ([`Emitter`]); [`Liquid::remove_within`] takes
//! particles out (a drain, a pipette, suction). [`Liquid::mesh`] splats the
//! particles into a grid and meshes it ([`crate::sculpt::surface_nets`]), a
//! smooth surface to draw where single particles would read as beads.
//!
//! Units are the caller's: give the radius and gravity in the same ones
//! (millimetres and mm/s², say).
//!
//! ```
//! use threers::liquid::Liquid;
//! use threers::math::Vector3;
//!
//! // water in a 20 mm cup (mm, mm/s²)
//! let mut w = Liquid::new(0.5, Vector3::new(0.0, 0.0, -9810.0));
//! w.pour(Vector3::new(0.0, 0.0, 15.0), Vector3::new(0.0, 0.0, 0.0), 2000.0);
//! let cup = |p: Vector3| {
//!     let q = Vector3::new(p.x.clamp(-10.0, 10.0), p.y.clamp(-10.0, 10.0), p.z.max(0.0));
//!     (q != p).then_some(q)
//! };
//! for _ in 0..30 {
//!     w.step(1.0 / 60.0, &cup);
//! }
//! assert!(w.count() > 0);
//! assert!(w.positions().iter().all(|p| p.z >= 0.0));
//! ```

use std::collections::HashMap;

use crate::math::Vector3;
use crate::sculpt::{surface_nets, NetMesh};

/// A source: particles a second, leaving `position` at `velocity` (spread
/// by `spread` across it, a fraction of its speed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emitter {
    pub position: Vector3,
    pub velocity: Vector3,
    pub rate: f32,
    pub spread: f32,
    carry: f32,
}

impl Emitter {
    pub fn new(position: Vector3, velocity: Vector3, rate: f32) -> Self {
        Self {
            position,
            velocity,
            rate,
            spread: 0.2,
            carry: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Liquid {
    /// A particle's radius (half the spacing at rest).
    pub radius: f32,
    /// The kernel's reach: four radii.
    pub h: f32,
    pub gravity: Vector3,
    /// XSPH viscosity, 0–1 (0.02 water, more for a thicker liquid).
    pub viscosity: f32,
    /// Constraint passes a step.
    pub iterations: usize,
    /// No more than this many: the oldest go first.
    pub max_particles: usize,
    /// Velocities kept a second (1 none lost; less settles it sooner).
    pub damping: f32,
    /// Of the speed along a surface it touches, the part lost each substep
    /// (0 slick, 1 it sticks): how a liquid clings to what it wets.
    pub friction: f32,
    pub emitters: Vec<Emitter>,
    x: Vec<Vector3>,
    v: Vec<Vector3>,
    age: Vec<f32>,
    rest: f32,
    /// The constraint's relaxation: a twentieth of its gradient's size at rest.
    relax: f32,
    seed: u32,
}

const EPS: f32 = 1e-6;

impl Liquid {
    pub fn new(radius: f32, gravity: Vector3) -> Self {
        let h = 4.0 * radius;
        let mut l = Self {
            radius,
            h,
            gravity,
            viscosity: 0.02,
            iterations: 3,
            max_particles: 20_000,
            damping: 0.6,
            friction: 0.0,
            emitters: Vec::new(),
            x: Vec::new(),
            v: Vec::new(),
            age: Vec::new(),
            rest: 1.0,
            relax: 1e-6,
            seed: 0x9e37_79b9,
        };
        // the density of a particle among neighbours at the rest spacing
        let d = 2.0 * radius;
        let n = (h / d).ceil() as i32;
        let mut rho = 0.0;
        let mut grads = Vec::new();
        for i in -n..=n {
            for j in -n..=n {
                for k in -n..=n {
                    let off = Vector3::new(i as f32, j as f32, k as f32) * d;
                    rho += l.poly6(off.length());
                    grads.push(l.spiky_grad(off));
                }
            }
        }
        l.rest = rho;
        let sum2: f32 = grads.iter().map(|g| g.dot(*g)).sum::<f32>() / (rho * rho);
        l.relax = 0.05 * sum2.max(1e-12);
        l
    }

    fn poly6(&self, r: f32) -> f32 {
        let h = self.h;
        if r >= h {
            return 0.0;
        }
        315.0 / (64.0 * std::f32::consts::PI * h.powi(9)) * (h * h - r * r).powi(3)
    }

    /// The spiky kernel's gradient at offset `d` (from the neighbour to the particle).
    fn spiky_grad(&self, d: Vector3) -> Vector3 {
        let r = d.length();
        if r >= self.h || r < EPS {
            return Vector3::new(0.0, 0.0, 0.0);
        }
        d * (-45.0 / (std::f32::consts::PI * self.h.powi(6)) * (self.h - r).powi(2) / r)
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

    /// One particle.
    pub fn spawn(&mut self, p: Vector3, v: Vector3) {
        if self.x.len() >= self.max_particles {
            // the oldest makes way
            let oldest = (0..self.age.len())
                .max_by(|&a, &b| self.age[a].total_cmp(&self.age[b]))
                .unwrap();
            self.x.swap_remove(oldest);
            self.v.swap_remove(oldest);
            self.age.swap_remove(oldest);
        }
        self.x.push(p);
        self.v.push(v);
        self.age.push(0.0);
    }

    /// A block of liquid of `volume` (cubic units) centred on `at`, at rest
    /// spacing.
    pub fn pour(&mut self, at: Vector3, v: Vector3, volume: f32) {
        let d = 2.0 * self.radius;
        let n = ((volume / d.powi(3)).cbrt().ceil() as i32).max(1);
        let half = (n - 1) as f32 * d * 0.5;
        for i in 0..n {
            for j in 0..n {
                for k in 0..n {
                    self.spawn(
                        at + Vector3::new(
                            i as f32 * d - half,
                            j as f32 * d - half,
                            k as f32 * d - half,
                        ),
                        v,
                    );
                }
            }
        }
    }

    /// Takes out the particles within `r` of `c`; how many.
    pub fn remove_within(&mut self, c: Vector3, r: f32) -> usize {
        let before = self.x.len();
        let mut i = 0;
        while i < self.x.len() {
            if self.x[i].distance_to(c) <= r {
                self.x.swap_remove(i);
                self.v.swap_remove(i);
                self.age.swap_remove(i);
            } else {
                i += 1;
            }
        }
        before - self.x.len()
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed & 0xffff) as f32 / 65535.0 - 0.5
    }

    fn key(&self, p: Vector3) -> (i32, i32, i32) {
        (
            (p.x / self.h).floor() as i32,
            (p.y / self.h).floor() as i32,
            (p.z / self.h).floor() as i32,
        )
    }

    /// Advances `dt`: emits, moves under gravity, solves the density
    /// constraints, keeps out of obstacles (`collide` returns where a point
    /// inside one should be), and takes the velocities from the move. Cut
    /// into substeps so no particle moves more than a radius in one.
    pub fn step(&mut self, dt: f32, collide: &dyn Fn(Vector3) -> Option<Vector3>) {
        if dt <= 0.0 {
            return;
        }
        let fastest =
            self.v.iter().map(|v| v.length()).fold(0.0, f32::max) + self.gravity.length() * dt;
        let n = ((fastest * dt / self.radius).ceil() as usize).clamp(1, 16);
        for _ in 0..n {
            self.substep(dt / n as f32, collide);
        }
    }

    fn substep(&mut self, dt: f32, collide: &dyn Fn(Vector3) -> Option<Vector3>) {
        // emit
        for e in 0..self.emitters.len() {
            let em = self.emitters[e];
            let mut carry = em.carry + em.rate * dt;
            while carry >= 1.0 {
                carry -= 1.0;
                let speed = em.velocity.length().max(1.0);
                let jitter =
                    Vector3::new(self.random(), self.random(), self.random()) * (em.spread * speed);
                let p = em.position
                    + Vector3::new(self.random(), self.random(), self.random()) * self.radius;
                self.spawn(p, em.velocity + jitter);
            }
            self.emitters[e].carry = carry;
        }
        let n = self.x.len();
        if n == 0 {
            return;
        }
        for a in &mut self.age {
            *a += dt;
        }
        let keep = self.damping.powf(dt);
        let mut p: Vec<Vector3> = (0..n)
            .map(|i| {
                self.v[i] = (self.v[i] + self.gravity * dt) * keep;
                self.x[i] + self.v[i] * dt
            })
            .collect();
        // what collisions moved each particle: a contact stops it, it must
        // not launch it, so this is taken off the velocity at the end
        let mut pushed = vec![Vector3::new(0.0, 0.0, 0.0); n];
        for (i, q) in p.iter_mut().enumerate() {
            if let Some(out) = collide(*q) {
                pushed[i] = pushed[i] + (out - *q);
                *q = out;
            }
        }
        // neighbours, found once a step from the predicted positions
        let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
        for (i, q) in p.iter().enumerate() {
            grid.entry(self.key(*q)).or_default().push(i as u32);
        }
        let neighbours: Vec<Vec<u32>> = (0..n)
            .map(|i| {
                let (a, b, c) = self.key(p[i]);
                let mut out = Vec::new();
                for dz in -1..=1 {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            if let Some(list) = grid.get(&(a + dx, b + dy, c + dz)) {
                                for &j in list {
                                    if j as usize != i && p[j as usize].distance_to(p[i]) < self.h {
                                        out.push(j);
                                    }
                                }
                            }
                        }
                    }
                }
                out
            })
            .collect();
        let relax = self.relax;
        let w_dq = self.poly6(0.2 * self.h);
        let mut lambda = vec![0.0f32; n];
        for _ in 0..self.iterations {
            for i in 0..n {
                let mut rho = self.poly6(0.0);
                let mut grad_i = Vector3::new(0.0, 0.0, 0.0);
                let mut sum2 = 0.0;
                for &j in &neighbours[i] {
                    let d = p[i] - p[j as usize];
                    rho += self.poly6(d.length());
                    let g = self.spiky_grad(d) * (1.0 / self.rest);
                    grad_i = grad_i + g;
                    sum2 += g.dot(g);
                }
                sum2 += grad_i.dot(grad_i);
                // only ever pushed apart: a free surface does not pull together
                let c = (rho / self.rest - 1.0).max(0.0);
                lambda[i] = -c / (sum2 + relax);
            }
            let dp: Vec<Vector3> = (0..n)
                .map(|i| {
                    let mut s = Vector3::new(0.0, 0.0, 0.0);
                    for &j in &neighbours[i] {
                        let d = p[i] - p[j as usize];
                        let corr = -0.1 * (self.poly6(d.length()) / w_dq).powi(4);
                        s = s + self.spiky_grad(d) * (lambda[i] + lambda[j as usize] + corr);
                    }
                    s * (1.0 / self.rest)
                })
                .collect();
            for i in 0..n {
                p[i] = p[i] + dp[i];
                if let Some(out) = collide(p[i]) {
                    pushed[i] = pushed[i] + (out - p[i]);
                    p[i] = out;
                }
            }
        }
        let mut v: Vec<Vector3> = (0..n)
            .map(|i| {
                let moved = p[i] - self.x[i];
                // inelastic: whatever of the move a collision made, and any
                // motion still into the surface, is not kept as speed
                let push = pushed[i];
                let l = push.length();
                if l < 1e-9 {
                    return moved * (1.0 / dt);
                }
                let n = push * (1.0 / l);
                let mut u = (moved - push) * (1.0 / dt);
                let into = u.dot(n);
                if into < 0.0 {
                    u = u - n * into;
                }
                // and along the surface it clings
                let normal = n * u.dot(n);
                normal + (u - normal) * (1.0 - self.friction)
            })
            .collect();
        // XSPH: each particle's velocity drawn toward its neighbours'
        if self.viscosity > 0.0 {
            let w0 = self.poly6(0.0);
            v = (0..n)
                .map(|i| {
                    let mut s = Vector3::new(0.0, 0.0, 0.0);
                    for &j in &neighbours[i] {
                        s = s
                            + (v[j as usize] - v[i])
                                * (self.poly6(p[i].distance_to(p[j as usize])) / w0);
                    }
                    v[i] + s * self.viscosity
                })
                .collect();
        }
        self.x = p;
        self.v = v;
    }

    /// How full of liquid each grid point is (1 at the rest density): the
    /// particles splatted by the kernel. `dims` points from `origin`, `cell`
    /// apart, x fastest.
    pub fn density_field(&self, origin: Vector3, cell: f32, dims: [usize; 3]) -> Vec<f32> {
        let mut f = vec![0.0f32; dims[0] * dims[1] * dims[2]];
        let reach = (self.h / cell).ceil() as i64;
        for q in &self.x {
            let g = (*q - origin) * (1.0 / cell);
            let (ci, cj, ck) = (g.x.round() as i64, g.y.round() as i64, g.z.round() as i64);
            for k in (ck - reach).max(0)..=(ck + reach).min(dims[2] as i64 - 1) {
                for j in (cj - reach).max(0)..=(cj + reach).min(dims[1] as i64 - 1) {
                    for i in (ci - reach).max(0)..=(ci + reach).min(dims[0] as i64 - 1) {
                        let pt = origin + Vector3::new(i as f32, j as f32, k as f32) * cell;
                        let w = self.poly6(pt.distance_to(*q));
                        if w > 0.0 {
                            f[(k as usize * dims[1] + j as usize) * dims[0] + i as usize] +=
                                w / self.rest;
                        }
                    }
                }
            }
        }
        f
    }

    /// The liquid's surface over a grid (where it is half full).
    pub fn mesh(&self, origin: Vector3, cell: f32, dims: [usize; 3]) -> NetMesh {
        self.mesh_at(origin, cell, dims, 0.5)
    }

    /// The surface where the liquid is `level` full (lower shows thin films
    /// and trickles, one particle deep, that the half-full surface misses).
    pub fn mesh_at(&self, origin: Vector3, cell: f32, dims: [usize; 3], level: f32) -> NetMesh {
        surface_nets(
            &self.density_field(origin, cell, dims),
            dims,
            origin,
            cell,
            level,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::new(x, y, z)
    }

    /// A box 20 × 20 open at the top, floor at 0.
    fn tank(p: Vector3) -> Option<Vector3> {
        let q = v(p.x.clamp(-10.0, 10.0), p.y.clamp(-10.0, 10.0), p.z.max(0.0));
        (q != p).then_some(q)
    }

    #[test]
    fn a_column_falls_spreads_and_settles_on_the_floor() {
        let mut w = Liquid::new(0.5, v(0.0, 0.0, -9810.0));
        w.pour(v(-5.0, 0.0, 6.0), v(0.0, 0.0, 0.0), 8.0 * 8.0 * 10.0);
        let n = w.count();
        for _ in 0..120 {
            w.step(1.0 / 60.0, &tank);
        }
        assert_eq!(w.count(), n);
        // all inside, low, and spread over the floor
        assert!(w
            .positions()
            .iter()
            .all(|p| p.z >= 0.0 && p.x.abs() <= 10.0 && p.y.abs() <= 10.0));
        let top = w.positions().iter().map(|p| p.z).fold(0.0, f32::max);
        assert!(top < 10.0, "still {top} high");
        let mean_x = w.positions().iter().map(|p| p.x).sum::<f32>() / n as f32;
        assert!(mean_x > -4.5, "did not spread: {mean_x}");
        // nearly still
        let speed = w.velocities().iter().map(|u| u.length()).sum::<f32>() / n as f32;
        assert!(speed < 200.0, "mean speed {speed}");
        // and not squeezed: as dense as at rest, no more
        let mut packed = 0;
        for i in 0..n {
            let near = (0..n)
                .filter(|&j| j != i && w.positions()[i].distance_to(w.positions()[j]) < 0.6)
                .count();
            packed += near;
        }
        assert!(
            (packed as f32 / n as f32) < 3.0,
            "particles crowd: {}",
            packed as f32 / n as f32
        );
    }

    #[test]
    fn landing_inside_a_solid_does_not_launch_it() {
        // a slab the liquid is poured into: pushed out of it, it rests on it
        let slab = |p: Vector3| (p.z < 5.0).then_some(v(p.x, p.y, 5.0));
        let mut w = Liquid::new(0.5, v(0.0, 0.0, -9810.0));
        w.pour(v(0.0, 0.0, 3.0), v(0.0, 0.0, 0.0), 125.0);
        for _ in 0..30 {
            w.step(1.0 / 60.0, &slab);
        }
        let top = w.positions().iter().map(|p| p.z).fold(f32::MIN, f32::max);
        assert!(top < 15.0, "thrown up to {top}");
        assert!(w.positions().iter().all(|p| p.z >= 5.0 - 1e-3));
    }

    #[test]
    fn on_a_slope_a_clinging_liquid_creeps_where_a_slick_one_runs() {
        // a 30° ramp falling toward +x
        let (sin, cos) = (30f32.to_radians().sin(), 30f32.to_radians().cos());
        let ramp = move |p: Vector3| {
            let d = p.x * sin + p.z * cos; // height above the ramp
            (d < 0.0).then(|| p - v(sin, 0.0, cos) * d)
        };
        let run = |friction: f32| {
            let mut w = Liquid::new(0.5, v(0.0, 0.0, -9810.0));
            w.friction = friction;
            w.pour(v(0.0, 0.0, 3.0), v(0.0, 0.0, 0.0), 64.0);
            for _ in 0..30 {
                w.step(1.0 / 60.0, &ramp);
            }
            w.positions().iter().map(|p| p.x).sum::<f32>() / w.count() as f32
        };
        let (slick, sticky) = (run(0.0), run(0.6));
        assert!(
            slick > 3.0 * sticky.max(1.0),
            "slick {slick}, sticky {sticky}"
        );
    }

    #[test]
    fn an_emitter_pours_at_its_rate_and_a_sink_drains() {
        let mut w = Liquid::new(0.5, v(0.0, 0.0, -9810.0));
        w.emitters
            .push(Emitter::new(v(0.0, 0.0, 5.0), v(0.0, 0.0, -50.0), 600.0));
        for _ in 0..60 {
            w.step(1.0 / 60.0, &tank);
        }
        assert!((w.count() as i32 - 600).abs() <= 2, "{}", w.count());
        let taken = w.remove_within(v(0.0, 0.0, 0.0), 50.0);
        assert_eq!(taken, 600);
        assert_eq!(w.count(), 0);
    }

    #[test]
    fn a_pool_meshes_to_a_surface() {
        let mut w = Liquid::new(0.5, v(0.0, 0.0, -9810.0));
        // 2.5 mm deep over the floor
        w.pour(v(0.0, 0.0, 6.0), v(0.0, 0.0, 0.0), 1000.0);
        for _ in 0..30 {
            w.step(1.0 / 60.0, &tank);
        }
        let m = w.mesh(v(-11.0, -11.0, -1.0), 0.5, [45, 45, 30]);
        assert!(m.triangle_count() > 100);
    }
}
