//! Cloth, soft solids, strands, sand and liquid in one solver, so that each
//! acts on the others.
//!
//! The crate's other position-based solvers each own their particles:
//! cloth drapes over colliders it is told about, a liquid runs into a
//! callback, and neither knows the other is there. Here everything is
//! particles in one list, and what makes a body cloth or sand is only which
//! constraints hold its particles — so sand poured on a sheet weighs it
//! down and is held up by it, a light body floats in a liquid and a heavy
//! one sinks, and wet hair hangs where the water pushed it.
//!
//! The method is XPBD with small steps (Macklin et al., *Small Steps in
//! Physics Simulation*, 2019): each frame is cut into substeps, and in each
//! the particles move freely and are then put back where their constraints
//! allow, once. A constraint's *compliance* is how far it gives for a unit
//! of force — 0 is rigid — and means the same whatever the step.
//!
//! | body | held by |
//! |---|---|
//! | [`Solver::add_cloth`] | edge lengths, and the distance across each pair of triangles (bending) |
//! | [`Solver::add_solid`] | edge lengths and the volume of each tetrahedron of a lattice |
//! | [`Solver::add_strands`] | segment lengths, and the distance to the next point but one (bending) |
//! | [`Solver::add_sand`] | contact with friction: it heaps |
//! | [`Solver::add_liquid`] | density (position-based fluids, Macklin and Müller 2013): it levels |
//!
//! Between bodies, particles are balls of [`Options::radius`] that may not
//! overlap, with friction; a liquid also counts its neighbours of other
//! bodies in its density, which is what presses on them from below and
//! floats them. A body's particles do not collide with each other except
//! in sand: cloth here does not fold onto itself.
//!
//! ```
//! use threers::math::Vector3;
//! use threers::pbd::{Collider, Options, SheetOptions, Solver};
//!
//! let mut world = Solver::new(Options::default());
//! world.colliders.push(Collider::floor(0.0));
//!
//! // A canvas held by its edges, and sawdust let fall on it. (Grains much
//! // heavier than the cloth's own points push between them: see below.)
//! let canvas = SheetOptions {
//!     density: 1.0,
//!     ..SheetOptions::default()
//! };
//! let sheet = world.add_sheet(
//!     Vector3::new(-0.3, 0.5, -0.3),
//!     Vector3::new(0.6, 0.0, 0.0),
//!     Vector3::new(0.0, 0.0, 0.6),
//!     [17, 17],
//!     &canvas,
//! );
//! world.pin_where(sheet, |p| p.x.abs() > 0.29 || p.z.abs() > 0.29);
//! let sand = world.add_sand(
//!     &|_| -1.0,
//!     Vector3::new(-0.1, 0.55, -0.1),
//!     Vector3::new(0.1, 0.75, 0.1),
//!     120.0,
//! );
//! for _ in 0..30 {
//!     world.step(1.0 / 60.0);
//! }
//! // The sawdust is on the canvas, not through it.
//! assert!(world.body_positions(sand).iter().all(|p| p.y > 0.1));
//! ```
//!
//! Bodies collide particle against particle, so a cloth needs points no
//! further apart than a particle is wide, and grains more than about ten
//! times as heavy as the cloth's points push through it: give the cloth
//! more points, or the grains less weight.
//!
//! Cloth **tears** where it is pulled harder than [`SheetOptions::tear`]:
//! the edge lets go, and [`Solver::triangles`] leaves out the triangles it
//! was part of. A closed cloth can be **inflated**
//! ([`Solver::inflate`]): it keeps a volume, as a balloon or a cushion
//! does, until it tears.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::math::Vector3;

/// What holds a body's particles together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cloth,
    Solid,
    Strand,
    Sand,
    Liquid,
}

/// A body: a run of the solver's particles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BodyId(pub usize);

/// How the whole moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub gravity: Vector3,
    /// Steps of the solver in one [`Solver::step`]. More is stiffer and
    /// steadier; 8 to 20 is usual.
    pub substeps: usize,
    /// The radius of every particle: two of different bodies are never
    /// nearer than twice this, and sand and liquid are filled at that
    /// spacing.
    pub radius: f32,
    /// Friction between particles of different bodies, and against
    /// colliders.
    pub friction: f32,
    /// Friction between grains of sand: what the slope of a heap is.
    pub sand_friction: f32,
    /// The share of its speed everything loses in a second.
    pub damping: f32,
    /// How much a liquid's particles take on their neighbours' velocity
    /// each step: its viscosity, 0 to about 0.1.
    pub viscosity: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            gravity: Vector3::new(0.0, -9.81, 0.0),
            substeps: 10,
            radius: 0.025,
            friction: 0.3,
            sand_friction: 0.6,
            damping: 0.02,
            viscosity: 0.02,
        }
    }
}

/// How a sheet of cloth is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SheetOptions {
    /// Mass for each square metre, in kg.
    pub density: f32,
    /// How far an edge gives for a unit of force; 0 does not stretch.
    pub stretch: f32,
    /// The same across a fold: larger folds more easily.
    pub bend: f32,
    /// The pull at which the cloth tears, in newtons for each metre of its
    /// width, taken as its mean over a [`Solver::step`]; 0 never tears. A torn edge holds nothing from then on, and
    /// the triangles beside it are gone from [`Solver::triangles`].
    pub tear: f32,
}

impl Default for SheetOptions {
    fn default() -> Self {
        SheetOptions {
            density: 0.3,
            stretch: 0.0,
            bend: 1e-2,
            tear: 0.0,
        }
    }
}

/// How a soft solid is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolidOptions {
    /// Mass for each cubic metre, in kg.
    pub density: f32,
    /// How far an edge gives for a unit of force; 0 is as stiff as the
    /// substeps make it.
    pub stretch: f32,
    /// The same for the volume of each tetrahedron.
    pub volume: f32,
}

impl Default for SolidOptions {
    fn default() -> Self {
        SolidOptions {
            density: 500.0,
            stretch: 1e-5,
            volume: 0.0,
        }
    }
}

/// How strands are made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrandOptions {
    /// The mass of each point, in kg.
    pub mass: f32,
    pub stretch: f32,
    /// How easily a strand bends; `f32::INFINITY` is a chain.
    pub bend: f32,
    /// Hold each strand's first point where it is.
    pub pin_roots: bool,
}

impl Default for StrandOptions {
    fn default() -> Self {
        StrandOptions {
            mass: 1e-3,
            stretch: 0.0,
            bend: 1.0,
            pin_roots: true,
        }
    }
}

/// Something that does not move, which particles stay out of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Collider {
    /// Everything on the far side of a plane from `normal`: `normal · p >=
    /// offset` is free.
    Plane {
        normal: Vector3,
        offset: f32,
    },
    Sphere {
        centre: Vector3,
        radius: f32,
    },
    /// A solid box.
    Box {
        min: Vector3,
        max: Vector3,
    },
    /// The inside of a box: a tank.
    Container {
        min: Vector3,
        max: Vector3,
    },
    Capsule {
        a: Vector3,
        b: Vector3,
        radius: f32,
    },
}

impl Collider {
    /// A floor at height `y`.
    pub fn floor(y: f32) -> Collider {
        Collider::Plane {
            normal: Vector3::new(0.0, 1.0, 0.0),
            offset: y,
        }
    }

    /// Calls `f` with the distance and the way out for each face of this
    /// collider near `p`: the six of a tank, one for anything else.
    fn faces(&self, p: Vector3, mut f: impl FnMut(f32, Vector3)) {
        if let Collider::Container { min, max } = *self {
            let (q, lo, hi) = (p.to_array(), min.to_array(), max.to_array());
            for a in 0..3 {
                let mut n = [0.0; 3];
                n[a] = 1.0;
                f(q[a] - lo[a], Vector3::new(n[0], n[1], n[2]));
                f(hi[a] - q[a], Vector3::new(-n[0], -n[1], -n[2]));
            }
        } else {
            let (d, n) = self.distance(p);
            f(d, n);
        }
    }

    /// How far `p` is from the surface (negative inside), and the way out.
    pub fn distance(&self, p: Vector3) -> (f32, Vector3) {
        match *self {
            Collider::Plane { normal, offset } => (normal.dot(p) - offset, normal),
            Collider::Sphere { centre, radius } => {
                let d = p - centre;
                let l = d.length();
                let n = if l > 1e-9 {
                    d * (1.0 / l)
                } else {
                    Vector3::new(0.0, 1.0, 0.0)
                };
                (l - radius, n)
            }
            Collider::Capsule { a, b, radius } => {
                let ab = b - a;
                let l2 = ab.dot(ab);
                let t = if l2 > 1e-12 {
                    ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Collider::Sphere {
                    centre: a + ab * t,
                    radius,
                }
                .distance(p)
            }
            Collider::Box { min, max } => {
                let c = (min + max) * 0.5;
                let half = (max - min) * 0.5;
                let q = (p - c).to_array();
                let h = half.to_array();
                let out = [0, 1, 2].map(|a| (q[a].abs() - h[a]).max(0.0));
                let outside = (out[0] * out[0] + out[1] * out[1] + out[2] * out[2]).sqrt();
                if outside > 0.0 {
                    let n = [0, 1, 2].map(|a| out[a] * q[a].signum() / outside);
                    (outside, Vector3::new(n[0], n[1], n[2]))
                } else {
                    // Inside: out by the nearest face.
                    let mut best = 0;
                    for a in 1..3 {
                        if h[a] - q[a].abs() < h[best] - q[best].abs() {
                            best = a;
                        }
                    }
                    let mut n = [0.0; 3];
                    n[best] = if q[best] < 0.0 { -1.0 } else { 1.0 };
                    (q[best].abs() - h[best], Vector3::new(n[0], n[1], n[2]))
                }
            }
            Collider::Container { min, max } => {
                let (p, lo, hi) = (p.to_array(), min.to_array(), max.to_array());
                let mut best = (f32::INFINITY, Vector3::ZERO);
                for a in 0..3 {
                    let mut n = [0.0; 3];
                    n[a] = 1.0;
                    let low = (p[a] - lo[a], Vector3::new(n[0], n[1], n[2]));
                    let high = (hi[a] - p[a], Vector3::new(-n[0], -n[1], -n[2]));
                    for c in [low, high] {
                        if c.0 < best.0 {
                            best = c;
                        }
                    }
                }
                best
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Distance {
    a: u32,
    b: u32,
    rest: f32,
    compliance: f32,
    /// The force, in newtons, past which it lets go; 0 never.
    tear: f32,
    /// For a link across a fold, the edge folded about; else `NONE`.
    hinge: [u32; 2],
    /// What it has pulled with over the step so far: the sum, over the
    /// substeps, of force × substep².
    load: f32,
}

const NONE: [u32; 2] = [u32::MAX; 2];

/// A volume a closed cloth is held to.
#[derive(Debug, Clone, Copy)]
struct Inflation {
    /// The volume it had when made, signed by the way its triangles wind.
    rest: f32,
    /// How many of those it is held to.
    pressure: f32,
    compliance: f32,
}

#[derive(Debug, Clone, Copy)]
struct Tet {
    p: [u32; 4],
    rest: f32,
    compliance: f32,
}

#[derive(Debug, Clone)]
struct Body {
    kind: Kind,
    range: Range<usize>,
    /// A cloth's triangles, in `Solver::tris`.
    tris: Range<usize>,
    inflation: Option<Inflation>,
    /// How many of its edges have torn.
    torn: usize,
}

/// Particles, what holds them, and what they run into.
#[derive(Debug, Clone)]
pub struct Solver {
    pub options: Options,
    pub colliders: Vec<Collider>,
    x: Vec<Vector3>,
    before: Vec<Vector3>,
    v: Vec<Vector3>,
    /// One over each particle's mass; 0 is held in place.
    w: Vec<f32>,
    /// The mass a pinned particle has when let go.
    mass: Vec<f32>,
    body: Vec<u32>,
    bodies: Vec<Body>,
    distances: Vec<Distance>,
    tets: Vec<Tet>,
    /// The cloths' triangles, by particle.
    tris: Vec<[u32; 3]>,
    /// The edges that have torn, lower particle first.
    torn: HashSet<[u32; 2]>,
    // Scratch, kept between steps.
    order: Vec<u32>,
    cells: HashMap<[i32; 3], Range<u32>>,
    lambda: Vec<f32>,
    density: Vec<f32>,
    shift: Vec<Vector3>,
    time: f64,
}

/// The kernels of position-based fluids, of reach `h`.
#[derive(Debug, Clone, Copy)]
struct Kernel {
    h: f32,
    poly6: f32,
    spiky: f32,
}

impl Kernel {
    fn new(h: f32) -> Kernel {
        let pi = std::f32::consts::PI;
        Kernel {
            h,
            poly6: 315.0 / (64.0 * pi * h.powi(9)),
            spiky: -45.0 / (pi * h.powi(6)),
        }
    }

    fn w(&self, r2: f32) -> f32 {
        let d = self.h * self.h - r2;
        if d > 0.0 {
            self.poly6 * d * d * d
        } else {
            0.0
        }
    }

    /// The gradient, for a separation `d` of length `r`.
    fn grad(&self, d: Vector3, r: f32) -> Vector3 {
        if r >= self.h || r < 1e-9 {
            return Vector3::ZERO;
        }
        let g = self.spiky * (self.h - r) * (self.h - r);
        d * (g / r)
    }
}

impl Solver {
    pub fn new(options: Options) -> Solver {
        Solver {
            options,
            colliders: Vec::new(),
            x: Vec::new(),
            before: Vec::new(),
            v: Vec::new(),
            w: Vec::new(),
            mass: Vec::new(),
            body: Vec::new(),
            bodies: Vec::new(),
            distances: Vec::new(),
            tets: Vec::new(),
            tris: Vec::new(),
            torn: HashSet::new(),
            order: Vec::new(),
            cells: HashMap::new(),
            lambda: Vec::new(),
            density: Vec::new(),
            shift: Vec::new(),
            time: 0.0,
        }
    }

    // ---- what is in it ----------------------------------------------------

    pub fn particle_count(&self) -> usize {
        self.x.len()
    }

    pub fn positions(&self) -> &[Vector3] {
        &self.x
    }

    pub fn velocities(&self) -> &[Vector3] {
        &self.v
    }

    pub fn body_count(&self) -> usize {
        self.bodies.len()
    }

    pub fn kind(&self, body: BodyId) -> Option<Kind> {
        self.bodies.get(body.0).map(|b| b.kind)
    }

    /// Which particles a body is.
    pub fn body_range(&self, body: BodyId) -> Range<usize> {
        self.bodies.get(body.0).map_or(0..0, |b| b.range.clone())
    }

    pub fn body_positions(&self, body: BodyId) -> &[Vector3] {
        &self.x[self.body_range(body)]
    }

    pub fn body_velocities(&self, body: BodyId) -> &[Vector3] {
        &self.v[self.body_range(body)]
    }

    /// The mass of a particle, held or not.
    pub fn mass(&self, i: usize) -> f32 {
        self.mass.get(i).copied().unwrap_or(0.0)
    }

    /// The middle of a body's mass.
    pub fn centre(&self, body: BodyId) -> Vector3 {
        let r = self.body_range(body);
        let (mut sum, mut total) = (Vector3::ZERO, 0.0);
        for i in r {
            sum = sum + self.x[i] * self.mass[i];
            total += self.mass[i];
        }
        if total > 0.0 {
            sum * (1.0 / total)
        } else {
            Vector3::ZERO
        }
    }

    /// How long it has run, in seconds.
    pub fn time(&self) -> f64 {
        self.time
    }

    fn push(&mut self, p: Vector3, v: Vector3, mass: f32) -> u32 {
        let mass = if mass.is_finite() && mass > 0.0 {
            mass
        } else {
            1.0
        };
        self.x.push(p);
        self.before.push(p);
        self.v.push(v);
        self.w.push(1.0 / mass);
        self.mass.push(mass);
        self.body.push(self.bodies.len() as u32);
        (self.x.len() - 1) as u32
    }

    fn close(&mut self, kind: Kind, from: usize) -> BodyId {
        self.bodies.push(Body {
            kind,
            range: from..self.x.len(),
            tris: 0..0,
            inflation: None,
            torn: 0,
        });
        BodyId(self.bodies.len() - 1)
    }

    fn link(&mut self, a: u32, b: u32, compliance: f32) {
        if a == b || !compliance.is_finite() {
            return;
        }
        let rest = (self.x[a as usize] - self.x[b as usize]).length();
        self.distances.push(Distance {
            a,
            b,
            rest,
            compliance: compliance.max(0.0),
            tear: 0.0,
            hinge: NONE,
            load: 0.0,
        });
    }

    /// Cloth from a triangle mesh. Points the triangles do not use are left
    /// out; indices out of range make no triangle.
    pub fn add_cloth(
        &mut self,
        positions: &[Vector3],
        triangles: &[[u32; 3]],
        options: &SheetOptions,
    ) -> BodyId {
        let from = self.x.len();
        let n = positions.len() as u32;
        let triangles: Vec<[u32; 3]> = triangles
            .iter()
            .copied()
            .filter(|t| t.iter().all(|&i| i < n) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
            .collect();
        // A third of each triangle's mass to each corner.
        let mut mass = vec![0.0f32; positions.len()];
        for t in &triangles {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            let area = (b - a).cross(c - a).length() * 0.5;
            for &i in t {
                mass[i as usize] += area * options.density / 3.0;
            }
        }
        let mut id = vec![u32::MAX; positions.len()];
        for (i, p) in positions.iter().enumerate() {
            if mass[i] > 0.0 {
                id[i] = self.push(*p, Vector3::ZERO, mass[i]);
            }
        }
        // Each edge once, with the corner across it on each side.
        let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        let mut order = Vec::new();
        for t in &triangles {
            for k in 0..3 {
                let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let key = (a.min(b), a.max(b));
                let across = edges.entry(key).or_insert_with(|| {
                    order.push(key);
                    Vec::new()
                });
                across.push(c);
            }
        }
        for key in order {
            if id[key.0 as usize] == u32::MAX || id[key.1 as usize] == u32::MAX {
                continue;
            }
            let (a, b) = (id[key.0 as usize], id[key.1 as usize]);
            let had = self.distances.len();
            self.link(a, b, options.stretch);
            if self.distances.len() > had && options.tear > 0.0 {
                // An edge stands for a strip of cloth about as wide as it
                // is long.
                let edge = &mut self.distances[had];
                edge.tear = options.tear * edge.rest;
            }
            let across = &edges[&key];
            if across.len() == 2 && across[0] != across[1] {
                let had = self.distances.len();
                self.link(id[across[0] as usize], id[across[1] as usize], options.bend);
                if self.distances.len() > had {
                    self.distances[had].hinge = [a.min(b), a.max(b)];
                }
            }
        }
        let first = self.tris.len();
        for t in &triangles {
            let t = t.map(|i| id[i as usize]);
            if t.iter().all(|&i| i != u32::MAX) {
                self.tris.push(t);
            }
        }
        let body = self.close(Kind::Cloth, from);
        self.bodies[body.0].tris = first..self.tris.len();
        body
    }

    /// A cloth's triangles that are still whole, as indices into
    /// [`body_positions`](Self::body_positions): those with a torn edge
    /// are left out.
    pub fn triangles(&self, body: BodyId) -> Vec<[u32; 3]> {
        let Some(b) = self.bodies.get(body.0) else {
            return Vec::new();
        };
        let from = b.range.start as u32;
        self.tris[b.tris.clone()]
            .iter()
            .filter(|t| {
                b.torn == 0
                    || (0..3).all(|k| {
                        let (p, q) = (t[k], t[(k + 1) % 3]);
                        !self.torn.contains(&[p.min(q), p.max(q)])
                    })
            })
            .map(|t| t.map(|i| i - from))
            .collect()
    }

    /// How many of a cloth's edges have torn.
    pub fn torn_edges(&self, body: BodyId) -> usize {
        self.bodies.get(body.0).map_or(0, |b| b.torn)
    }

    /// The volume a cloth's triangles enclose, if they close: positive
    /// when they wind counter-clockwise seen from outside.
    pub fn volume(&self, body: BodyId) -> f32 {
        let Some(b) = self.bodies.get(body.0) else {
            return 0.0;
        };
        self.tris[b.tris.clone()]
            .iter()
            .map(|t| {
                let [p, q, r] = t.map(|i| self.x[i as usize]);
                p.dot(q.cross(r)) / 6.0
            })
            .sum()
    }

    /// Holds a closed cloth to `pressure` times the volume it had when
    /// first inflated: 1 keeps it as full as it was, more blows it up as
    /// far as its cloth gives, less lets it down. `compliance` is how far it gives way
    /// under a load; 0 not at all. Returns false, and does nothing, if
    /// `body` is not a cloth enclosing a volume. A cloth that tears lets
    /// its air out.
    pub fn inflate(&mut self, body: BodyId, pressure: f32, compliance: f32) -> bool {
        let rest = match self.bodies.get(body.0).and_then(|b| b.inflation) {
            Some(i) => i.rest,
            None => self.volume(body),
        };
        if !(rest.abs() > 1e-12) || !pressure.is_finite() || !compliance.is_finite() {
            return false;
        }
        self.bodies[body.0].inflation = Some(Inflation {
            rest,
            pressure: pressure.max(0.0),
            compliance: compliance.max(0.0),
        });
        true
    }

    /// Lets a cloth's air out.
    pub fn deflate(&mut self, body: BodyId) {
        if let Some(b) = self.bodies.get_mut(body.0) {
            b.inflation = None;
        }
    }

    /// Gives a particle a mass: a weight sewn into a hem. A held particle
    /// stays held, and has the mass when let go.
    pub fn set_mass(&mut self, i: usize, mass: f32) {
        if i < self.x.len() && mass.is_finite() && mass > 0.0 {
            self.mass[i] = mass;
            if self.w[i] > 0.0 {
                self.w[i] = 1.0 / mass;
            }
        }
    }

    /// A rectangular sheet of cloth: `points` along `u` and `v` from
    /// `corner`, each side as long as the vector.
    pub fn add_sheet(
        &mut self,
        corner: Vector3,
        u: Vector3,
        v: Vector3,
        points: [usize; 2],
        options: &SheetOptions,
    ) -> BodyId {
        let [nu, nv] = points.map(|n| n.max(2));
        let mut pos = Vec::with_capacity(nu * nv);
        for j in 0..nv {
            for i in 0..nu {
                pos.push(
                    corner + u * (i as f32 / (nu - 1) as f32) + v * (j as f32 / (nv - 1) as f32),
                );
            }
        }
        let mut tris = Vec::new();
        for j in 0..nv - 1 {
            for i in 0..nu - 1 {
                let a = (j * nu + i) as u32;
                let (b, c, d) = (a + 1, a + nu as u32, a + nu as u32 + 1);
                // Diagonals alternate, so it has no grain.
                if (i + j) % 2 == 0 {
                    tris.push([a, b, d]);
                    tris.push([a, d, c]);
                } else {
                    tris.push([a, b, c]);
                    tris.push([b, d, c]);
                }
            }
        }
        self.add_cloth(&pos, &tris, options)
    }

    /// A soft solid: a lattice of spacing twice the particle radius filling
    /// where a distance is below 0, between `lo` and `hi`.
    pub fn add_solid(
        &mut self,
        shape: &dyn Fn(Vector3) -> f32,
        lo: Vector3,
        hi: Vector3,
        options: &SolidOptions,
    ) -> BodyId {
        let from = self.x.len();
        let d = 2.0 * self.options.radius;
        let n = lattice(lo, hi, d);
        let at = |c: [usize; 3]| lo + Vector3::new(c[0] as f32, c[1] as f32, c[2] as f32) * d;
        // The cubes whose middle is inside, and the corners they use.
        let mut node: HashMap<[usize; 3], u32> = HashMap::new();
        let mut cubes = Vec::new();
        for k in 0..n[2].saturating_sub(1) {
            for j in 0..n[1].saturating_sub(1) {
                for i in 0..n[0].saturating_sub(1) {
                    let mid = at([i, j, k]) + Vector3::new(d, d, d) * 0.5;
                    if shape(mid) < 0.0 {
                        cubes.push([i, j, k]);
                    }
                }
            }
        }
        let mass = options.density * d * d * d;
        let mut seen: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
        for c in cubes {
            let mut corner = [0u32; 8];
            for (k, slot) in corner.iter_mut().enumerate() {
                let key = [c[0] + (k & 1), c[1] + ((k >> 1) & 1), c[2] + ((k >> 2) & 1)];
                *slot = match node.get(&key) {
                    Some(i) => *i,
                    None => {
                        let i = self.push(at(key), Vector3::ZERO, mass);
                        node.insert(key, i);
                        i
                    }
                };
            }
            // Six tetrahedra round the diagonal from corner 0 to corner 7.
            for path in [[1, 3], [3, 2], [2, 6], [6, 4], [4, 5], [5, 1]] {
                let p = [corner[0], corner[path[0]], corner[path[1]], corner[7]];
                let rest = tet_volume(p.map(|i| self.x[i as usize]));
                self.tets.push(Tet {
                    p,
                    rest,
                    compliance: options.volume.max(0.0),
                });
                for a in 0..4 {
                    for b in a + 1..4 {
                        let key = (p[a].min(p[b]), p[a].max(p[b]));
                        if seen.insert(key) {
                            self.link(key.0, key.1, options.stretch);
                        }
                    }
                }
            }
        }
        self.close(Kind::Solid, from)
    }

    /// Strands: each a run of points, root first.
    pub fn add_strands(&mut self, strands: &[Vec<Vector3>], options: &StrandOptions) -> BodyId {
        let from = self.x.len();
        for s in strands {
            let first = self.x.len() as u32;
            for p in s {
                self.push(*p, Vector3::ZERO, options.mass);
            }
            for k in 1..s.len() as u32 {
                self.link(first + k - 1, first + k, options.stretch);
                if k >= 2 {
                    self.link(first + k - 2, first + k, options.bend);
                }
            }
            if options.pin_roots && !s.is_empty() {
                self.pin(first as usize);
            }
        }
        self.close(Kind::Strand, from)
    }

    /// Grown hair as strands, roots held. [`Self::write_hair`] puts the
    /// result back.
    pub fn add_hair(
        &mut self,
        hair: &crate::fur::strands::HairStrands,
        options: &StrandOptions,
    ) -> BodyId {
        let strands: Vec<Vec<Vector3>> =
            (0..hair.count()).map(|i| hair.strand(i).to_vec()).collect();
        self.add_strands(&strands, options)
    }

    /// The strands of `body` as they are now, into the hair they were made
    /// from.
    pub fn write_hair(&self, body: BodyId, hair: &mut crate::fur::strands::HairStrands) {
        for (to, p) in hair.points.iter_mut().zip(self.body_positions(body)) {
            *to = *p;
        }
    }

    fn fill(
        &mut self,
        kind: Kind,
        shape: &dyn Fn(Vector3) -> f32,
        lo: Vector3,
        hi: Vector3,
        density: f32,
    ) -> BodyId {
        let from = self.x.len();
        let d = 2.0 * self.options.radius;
        let n = lattice(lo, hi, d);
        let mass = density * d * d * d;
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    let mut p =
                        lo + Vector3::new(i as f32 + 0.5, j as f32 + 0.5, k as f32 + 0.5) * d;
                    if kind == Kind::Sand {
                        // Grains in a perfect stack stay one: a little off.
                        let r = |s: u64| {
                            let h = mix((i + 1013 * j + 1_000_003 * k) as u64, s);
                            ((h >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.1 * d
                        };
                        p = p + Vector3::new(r(1), r(2), r(3));
                    }
                    if shape(p) < 0.0 {
                        self.push(p, Vector3::ZERO, mass);
                    }
                }
            }
        }
        self.close(kind, from)
    }

    /// Sand filling where a distance is below 0, between `lo` and `hi`;
    /// `density` in kg/m³.
    pub fn add_sand(
        &mut self,
        shape: &dyn Fn(Vector3) -> f32,
        lo: Vector3,
        hi: Vector3,
        density: f32,
    ) -> BodyId {
        self.fill(Kind::Sand, shape, lo, hi, density)
    }

    /// Liquid filling where a distance is below 0, between `lo` and `hi`;
    /// `density` in kg/m³.
    pub fn add_liquid(
        &mut self,
        shape: &dyn Fn(Vector3) -> f32,
        lo: Vector3,
        hi: Vector3,
        density: f32,
    ) -> BodyId {
        self.fill(Kind::Liquid, shape, lo, hi, density)
    }

    /// Hold a particle where it is.
    pub fn pin(&mut self, i: usize) {
        if let Some(w) = self.w.get_mut(i) {
            *w = 0.0;
            self.v[i] = Vector3::ZERO;
        }
    }

    /// Let a particle go.
    pub fn unpin(&mut self, i: usize) {
        if i < self.w.len() {
            self.w[i] = 1.0 / self.mass[i];
        }
    }

    pub fn is_pinned(&self, i: usize) -> bool {
        self.w.get(i) == Some(&0.0)
    }

    /// Hold the particles of a body `test` says to; how many that was.
    pub fn pin_where(&mut self, body: BodyId, test: impl Fn(Vector3) -> bool) -> usize {
        let mut n = 0;
        for i in self.body_range(body) {
            if test(self.x[i]) {
                self.pin(i);
                n += 1;
            }
        }
        n
    }

    /// Put a held particle somewhere else: what is tied to it follows.
    pub fn move_pin(&mut self, i: usize, to: Vector3) {
        if self.is_pinned(i) {
            self.x[i] = to;
        }
    }

    /// Set the velocity of every particle of a body.
    pub fn set_velocity(&mut self, body: BodyId, v: Vector3) {
        for i in self.body_range(body) {
            if self.w[i] > 0.0 {
                self.v[i] = v;
            }
        }
    }

    /// Mass times velocity, over everything that is free to move.
    pub fn momentum(&self) -> Vector3 {
        let mut p = Vector3::ZERO;
        for i in 0..self.x.len() {
            if self.w[i] > 0.0 {
                p = p + self.v[i] * self.mass[i];
            }
        }
        p
    }

    // ---- stepping ---------------------------------------------------------

    /// Moves everything on by `dt`.
    pub fn step(&mut self, dt: f32) {
        if !(dt > 0.0) || !dt.is_finite() || self.x.is_empty() {
            return;
        }
        let n = self.options.substeps.max(1);
        let h = dt / n as f32;
        for _ in 0..n {
            self.substep(h);
        }
        self.tear(h, n);
        self.time += f64::from(dt);
    }

    fn substep(&mut self, h: f32) {
        let g = self.options.gravity;
        for i in 0..self.x.len() {
            self.before[i] = self.x[i];
            if self.w[i] > 0.0 {
                self.v[i] = self.v[i] + g * h;
                self.x[i] = self.x[i] + self.v[i] * h;
            }
        }
        let r = self.options.radius;
        let reach = 2.0 * r;
        let kernel = Kernel::new(2.1 * reach);
        let any_liquid = self.bodies.iter().any(|b| b.kind == Kind::Liquid);
        let any_loose = self.bodies.len() > 1 || self.bodies.iter().any(|b| b.kind == Kind::Sand);
        let cell = if any_liquid { kernel.h } else { reach };
        if any_liquid || any_loose {
            self.sort(cell);
        }
        // Air before cloth: where the two disagree, the cloth has the last
        // word, and a ball is blown up no further than it stretches.
        self.solve_inflation(h);
        self.solve_distances(h);
        self.solve_volumes(h);
        if any_liquid {
            self.solve_density(&kernel, cell);
        }
        if any_loose {
            self.solve_contacts(cell);
        }
        self.solve_colliders();
        let keep = (1.0 - self.options.damping * h).clamp(0.0, 1.0);
        for i in 0..self.x.len() {
            if self.w[i] > 0.0 {
                self.v[i] = (self.x[i] - self.before[i]) * (keep / h);
            } else {
                self.v[i] = Vector3::ZERO;
            }
        }
        if any_liquid && self.options.viscosity > 0.0 {
            self.smooth_liquid(&kernel, cell);
        }
    }

    fn key(p: Vector3, cell: f32) -> [i32; 3] {
        let f = |x: f32| (x / cell).floor().clamp(-1e9, 1e9) as i32;
        [f(p.x), f(p.y), f(p.z)]
    }

    /// The particles by the cell they are in.
    fn sort(&mut self, cell: f32) {
        let n = self.x.len();
        let mut keyed: Vec<([i32; 3], u32)> = (0..n)
            .map(|i| (Self::key(self.x[i], cell), i as u32))
            .collect();
        keyed.sort_unstable();
        self.order.clear();
        self.cells.clear();
        let mut start = 0;
        for i in 0..n {
            self.order.push(keyed[i].1);
            if i + 1 == n || keyed[i + 1].0 != keyed[i].0 {
                self.cells.insert(keyed[i].0, start as u32..(i + 1) as u32);
                start = i + 1;
            }
        }
    }

    /// Calls `f` with each particle in the 27 cells round `p`.
    fn near(&self, p: Vector3, cell: f32, mut f: impl FnMut(usize)) {
        let c = Self::key(p, cell);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(r) = self.cells.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) {
                        for k in r.clone() {
                            f(self.order[k as usize] as usize);
                        }
                    }
                }
            }
        }
    }

    fn solve_distances(&mut self, h: f32) {
        for k in 0..self.distances.len() {
            let c = self.distances[k];
            let (a, b) = (c.a as usize, c.b as usize);
            let w = self.w[a] + self.w[b];
            if w <= 0.0 {
                continue;
            }
            let d = self.x[a] - self.x[b];
            let len = d.length();
            if len < 1e-9 {
                continue;
            }
            let push = -(len - c.rest) / (w + c.compliance / (h * h));
            self.distances[k].load -= push;
            let step = d * (push / len);
            self.x[a] = self.x[a] + step * self.w[a];
            self.x[b] = self.x[b] - step * self.w[b];
        }
    }

    /// Tears the edges that pulled, over the `n` substeps of `h` just
    /// done, harder than they bear. The pull is the step's mean: one
    /// substep's is mostly the solver's own noise.
    fn tear(&mut self, h: f32, n: usize) {
        let mut torn = false;
        for k in 0..self.distances.len() {
            let c = self.distances[k];
            self.distances[k].load = 0.0;
            if c.tear > 0.0 && c.load / (h * h * n as f32) > c.tear {
                let edge = [c.a.min(c.b), c.a.max(c.b)];
                if self.torn.insert(edge) {
                    self.bodies[self.body[c.a as usize] as usize].torn += 1;
                }
                torn = true;
            }
        }
        if torn {
            let gone = &self.torn;
            self.distances.retain(|c| {
                let edge = [c.a.min(c.b), c.a.max(c.b)];
                !(c.tear > 0.0 && gone.contains(&edge)) && !gone.contains(&c.hinge)
            });
        }
    }

    /// Holds each inflated cloth to its volume.
    fn solve_inflation(&mut self, h: f32) {
        for b in 0..self.bodies.len() {
            let Some(air) = self.bodies[b].inflation else {
                continue;
            };
            if self.bodies[b].torn > 0 {
                self.bodies[b].inflation = None;
                continue;
            }
            let (range, tris) = (self.bodies[b].range.clone(), self.bodies[b].tris.clone());
            let from = range.start;
            // How the volume changes as each point moves.
            let mut grad = vec![Vector3::ZERO; range.len()];
            let mut volume = 0.0;
            for t in &self.tris[tris] {
                let [p, q, r] = t.map(|i| self.x[i as usize]);
                volume += p.dot(q.cross(r)) / 6.0;
                let [i, j, k] = t.map(|i| i as usize - from);
                grad[i] = grad[i] + q.cross(r) * (1.0 / 6.0);
                grad[j] = grad[j] + r.cross(p) * (1.0 / 6.0);
                grad[k] = grad[k] + p.cross(q) * (1.0 / 6.0);
            }
            let mut sum = 0.0;
            for (k, g) in grad.iter().enumerate() {
                sum += self.w[from + k] * g.dot(*g);
            }
            if !(sum > 1e-20) {
                continue;
            }
            let push = -(volume - air.pressure * air.rest) / (sum + air.compliance / (h * h));
            for (k, g) in grad.iter().enumerate() {
                let i = from + k;
                self.x[i] = self.x[i] + *g * (push * self.w[i]);
            }
        }
    }

    fn solve_volumes(&mut self, h: f32) {
        for t in &self.tets {
            let p = t.p.map(|i| self.x[i as usize]);
            // How the volume changes as each corner moves.
            let grad = [
                (p[3] - p[1]).cross(p[2] - p[1]),
                (p[2] - p[0]).cross(p[3] - p[0]),
                (p[3] - p[0]).cross(p[1] - p[0]),
                (p[1] - p[0]).cross(p[2] - p[0]),
            ];
            let mut sum = 0.0;
            for k in 0..4 {
                sum += self.w[t.p[k] as usize] * grad[k].dot(grad[k]);
            }
            if sum <= 1e-20 {
                continue;
            }
            let c = 6.0 * (tet_volume(p) - t.rest);
            let push = -c / (sum + t.compliance / (h * h));
            for k in 0..4 {
                let i = t.p[k] as usize;
                self.x[i] = self.x[i] + grad[k] * (push * self.w[i]);
            }
        }
    }

    /// No liquid denser than at rest: position-based fluids. Neighbours of
    /// other bodies count towards the density, and are pushed back.
    fn solve_density(&mut self, kernel: &Kernel, cell: f32) {
        let n = self.x.len();
        let spacing = 2.0 * self.options.radius;
        // What a particle deep in a lattice at rest has round it.
        let (rest, slack) = rest_density(kernel, spacing);
        self.lambda.clear();
        self.lambda.resize(n, 0.0);
        self.density.clear();
        self.density.resize(n, 0.0);
        let liquid = |s: &Solver, i: usize| s.bodies[s.body[i] as usize].kind == Kind::Liquid;
        for i in 0..n {
            if !liquid(self, i) || self.w[i] <= 0.0 {
                continue;
            }
            let p = self.x[i];
            let mut rho = 0.0;
            let mut own = Vector3::ZERO;
            let mut others = 0.0;
            self.near(p, cell, |j| {
                let d = p - self.x[j];
                let r2 = d.dot(d);
                if r2 >= kernel.h * kernel.h {
                    return;
                }
                rho += kernel.w(r2);
                if j != i {
                    let g = kernel.grad(d, r2.sqrt()) * (1.0 / rest);
                    own = own + g;
                    others += g.dot(g);
                }
            });
            // A wall stands for the liquid that would be behind it: without
            // that a particle at a wall reads as thin, and the liquid packs
            // itself against every side of its tank.
            let mut full = rho / rest;
            for c in &self.colliders {
                c.faces(p, |d, normal| {
                    let (share, slope) = behind_wall(d / kernel.h);
                    full += share;
                    own = own + normal * (slope / kernel.h);
                });
            }
            self.density[i] = full;
            // One-sided: it is pushed apart, never drawn together, so a
            // free surface does not clump.
            let c = (full - 1.0).max(0.0);
            self.lambda[i] = -c / (own.dot(own) + others + slack);
        }
        self.shift.clear();
        self.shift.resize(n, Vector3::ZERO);
        for i in 0..n {
            if !liquid(self, i) || self.w[i] <= 0.0 {
                continue;
            }
            let p = self.x[i];
            let li = self.lambda[i];
            let mut mine = Vector3::ZERO;
            let mut theirs: Vec<(usize, Vector3)> = Vec::new();
            self.near(p, cell, |j| {
                if j == i {
                    return;
                }
                let d = p - self.x[j];
                let r2 = d.dot(d);
                if r2 >= kernel.h * kernel.h {
                    return;
                }
                let g = kernel.grad(d, r2.sqrt()) * (1.0 / rest);
                if liquid(self, j) && self.body[j] == self.body[i] {
                    mine = mine + g * (li + self.lambda[j]);
                } else if li != 0.0 {
                    // Something else in the liquid: the two share the push
                    // by how light each is.
                    let w = self.w[i] + self.w[j];
                    if w > 0.0 {
                        mine = mine + g * (li * 2.0 * self.w[i] / w);
                        theirs.push((j, g * (-li * 2.0 * self.w[j] / w)));
                    }
                }
            });
            if li != 0.0 {
                for c in &self.colliders {
                    c.faces(p, |d, normal| {
                        let (_, slope) = behind_wall(d / kernel.h);
                        mine = mine + normal * (li * slope / kernel.h);
                    });
                }
            }
            self.shift[i] = self.shift[i] + mine;
            for (j, s) in theirs {
                self.shift[j] = self.shift[j] + s;
            }
        }
        for i in 0..n {
            if self.w[i] > 0.0 {
                self.x[i] = self.x[i] + self.shift[i];
            }
        }
    }

    /// A liquid's particles take a little of their neighbours' velocity
    /// (XSPH).
    fn smooth_liquid(&mut self, kernel: &Kernel, cell: f32) {
        let n = self.x.len();
        let c = self.options.viscosity.clamp(0.0, 1.0);
        self.shift.clear();
        self.shift.resize(n, Vector3::ZERO);
        for i in 0..n {
            let b = self.body[i];
            if self.bodies[b as usize].kind != Kind::Liquid || self.w[i] <= 0.0 {
                continue;
            }
            let p = self.x[i];
            let (mut sum, mut total) = (Vector3::ZERO, 0.0);
            self.near(p, cell, |j| {
                if j == i || self.body[j] != b {
                    return;
                }
                let d = p - self.x[j];
                let w = kernel.w(d.dot(d));
                sum = sum + (self.v[j] - self.v[i]) * w;
                total += w;
            });
            if total > 0.0 {
                self.shift[i] = sum * (c / total);
            }
        }
        for i in 0..n {
            self.v[i] = self.v[i] + self.shift[i];
        }
    }

    /// No two particles that are not held together nearer than their radii,
    /// with friction between them.
    fn solve_contacts(&mut self, cell: f32) {
        let n = self.x.len();
        let reach = 2.0 * self.options.radius;
        for i in 0..n {
            let bi = self.body[i];
            let ki = self.bodies[bi as usize].kind;
            let p = self.x[i];
            let c = Self::key(p, cell);
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let Some(r) = self.cells.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else {
                            continue;
                        };
                        for k in r.clone() {
                            let j = self.order[k as usize] as usize;
                            // Each pair once.
                            if j <= i {
                                continue;
                            }
                            let bj = self.body[j];
                            let same = bi == bj;
                            if same && ki != Kind::Sand {
                                continue;
                            }
                            let w = self.w[i] + self.w[j];
                            if w <= 0.0 {
                                continue;
                            }
                            let d = self.x[i] - self.x[j];
                            let r2 = d.dot(d);
                            if r2 >= reach * reach || r2 < 1e-18 {
                                continue;
                            }
                            let len = r2.sqrt();
                            let normal = d * (1.0 / len);
                            let depth = reach - len;
                            let (wi, wj) = (self.w[i] / w, self.w[j] / w);
                            self.x[i] = self.x[i] + normal * (depth * wi);
                            self.x[j] = self.x[j] - normal * (depth * wj);
                            // Friction: take off the slide across the
                            // contact, all of it if it is small against how
                            // hard they are pressed together.
                            let kj = self.bodies[bj as usize].kind;
                            let mu = if ki == Kind::Liquid || kj == Kind::Liquid {
                                0.0
                            } else if same {
                                self.options.sand_friction
                            } else {
                                self.options.friction
                            };
                            if mu <= 0.0 {
                                continue;
                            }
                            let slide = (self.x[i] - self.before[i]) - (self.x[j] - self.before[j]);
                            let across = slide - normal * slide.dot(normal);
                            let moved = across.length();
                            if moved < 1e-12 {
                                continue;
                            }
                            let take = if moved < mu * depth {
                                1.0
                            } else {
                                mu * depth / moved
                            };
                            self.x[i] = self.x[i] - across * (take * wi);
                            self.x[j] = self.x[j] + across * (take * wj);
                        }
                    }
                }
            }
        }
    }

    fn solve_colliders(&mut self) {
        if self.colliders.is_empty() {
            return;
        }
        let r = self.options.radius;
        let mu = self.options.friction;
        for i in 0..self.x.len() {
            if self.w[i] <= 0.0 {
                continue;
            }
            let liquid = self.bodies[self.body[i] as usize].kind == Kind::Liquid;
            for c in &self.colliders {
                let (d, normal) = c.distance(self.x[i]);
                if !(d < r) {
                    continue;
                }
                let depth = r - d;
                self.x[i] = self.x[i] + normal * depth;
                if liquid || mu <= 0.0 {
                    continue;
                }
                let slide = self.x[i] - self.before[i];
                let across = slide - normal * slide.dot(normal);
                let moved = across.length();
                if moved < 1e-12 {
                    continue;
                }
                let take = if moved < mu * depth {
                    1.0
                } else {
                    mu * depth / moved
                };
                self.x[i] = self.x[i] - across * take;
            }
        }
    }

    /// How dense a liquid is at each of its particles, 1 being at rest, as
    /// of the last step; 0 for particles of other bodies.
    pub fn densities(&self) -> &[f32] {
        &self.density
    }
}

/// How many lattice points of spacing `d` fit between `lo` and `hi`.
fn lattice(lo: Vector3, hi: Vector3, d: f32) -> [usize; 3] {
    let size = (hi - lo).to_array();
    size.map(|s| {
        if s.is_finite() && s > 0.0 {
            ((s / d + 1e-4).floor() as usize).min(1024)
        } else {
            0
        }
    })
}

fn tet_volume(p: [Vector3; 4]) -> f32 {
    (p[1] - p[0]).cross(p[2] - p[0]).dot(p[3] - p[0]) / 6.0
}

/// The density a particle in a cubic lattice of `spacing` has by `kernel`,
/// and a tenth of the squared gradients there: the slack that keeps the
/// constraint calm where a particle has few neighbours.
fn rest_density(kernel: &Kernel, spacing: f32) -> (f32, f32) {
    let reach = (kernel.h / spacing).ceil() as i32;
    let mut rho = 0.0;
    let mut grads = 0.0;
    for k in -reach..=reach {
        for j in -reach..=reach {
            for i in -reach..=reach {
                let d = Vector3::new(i as f32, j as f32, k as f32) * spacing;
                let r2 = d.dot(d);
                rho += kernel.w(r2);
                let g = kernel.grad(d, r2.sqrt());
                grads += g.dot(g);
            }
        }
    }
    (rho, 0.1 * grads / (rho * rho))
}

/// The share of a particle's kernel that lies behind a wall `t` kernel
/// reaches away, and how that share changes with `t`. The kernel (h² −
/// r²)³ summed over a plane at height z is as (h² − z²)⁴.
fn behind_wall(t: f32) -> (f32, f32) {
    if !(t < 1.0) {
        return (0.0, 0.0);
    }
    let t = t.max(0.0);
    let t2 = t * t;
    // The integral of (1 − z²)⁴ from 0 to t, and from −1 to 1.
    let to = t * (1.0 + t2 * (-4.0 / 3.0 + t2 * (6.0 / 5.0 + t2 * (-4.0 / 7.0 + t2 / 9.0))));
    let all = 256.0 / 315.0;
    let one = 1.0 - t2;
    ((all / 2.0 - to) / all, -(one * one * one * one) / all)
}

fn mix(a: u64, b: u64) -> u64 {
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

    fn ball(centre: Vector3, radius: f32) -> impl Fn(Vector3) -> f32 {
        move |p: Vector3| (p - centre).length() - radius
    }

    fn block(lo: Vector3, hi: Vector3) -> impl Fn(Vector3) -> f32 {
        move |p: Vector3| {
            let (p, l, h) = (p.to_array(), lo.to_array(), hi.to_array());
            (0..3)
                .map(|a| (l[a] - p[a]).max(p[a] - h[a]))
                .fold(f32::MIN, f32::max)
        }
    }

    /// The first zero of J0 and the function itself, by its series.
    const J0_ZERO: f32 = 2.404_825_6;
    fn j0(x: f32) -> f32 {
        let q = x * x / 4.0;
        let (mut term, mut sum) = (1.0f32, 1.0f32);
        for k in 1..12 {
            term *= -q / (k * k) as f32;
            sum += term;
        }
        sum
    }

    /// A hanging chain swings in its first mode with the period theory
    /// gives: 2π / (2.405 / 2 · √(g / L)).
    #[test]
    fn a_hanging_chain_swings_at_its_period() {
        let mut s = Solver::new(Options {
            substeps: 20,
            damping: 0.0,
            ..Default::default()
        });
        let (length, n) = (1.0f32, 40);
        // The mode's shape: J0(2.405 √(s / L)), s from the free end.
        let points: Vec<Vector3> = (0..=n)
            .map(|k| {
                let down = length * k as f32 / n as f32;
                let from_end = length - down;
                v(0.02 * j0(J0_ZERO * (from_end / length).sqrt()), -down, 0.0)
            })
            .collect();
        let chain = s.add_strands(
            &[points],
            &StrandOptions {
                bend: f32::INFINITY,
                ..Default::default()
            },
        );
        let tip = s.body_range(chain).end - 1;
        let dt = 1.0 / 240.0;
        let mut crossings = Vec::new();
        let mut last = s.positions()[tip].x;
        for k in 0..720 {
            s.step(dt);
            let now = s.positions()[tip].x;
            if last > 0.0 && now <= 0.0 || last < 0.0 && now >= 0.0 {
                // Where between the two steps it crossed.
                crossings.push((k as f32 + last / (last - now)) * dt);
            }
            last = now;
        }
        assert!(crossings.len() >= 3, "{crossings:?}");
        let period = 2.0 * (crossings[2] - crossings[0]) / 2.0;
        let want = 2.0 * std::f32::consts::PI / (J0_ZERO / 2.0 * (9.81f32 / length).sqrt());
        assert!(
            (period - want).abs() < 0.03 * want,
            "{period} against {want}"
        );
        // And it is as long as it was.
        let p = s.body_positions(chain);
        let len: f32 = p.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        assert!((len - length).abs() < 0.01 * length, "{len}");
    }

    /// Canvas, 1 kg a square metre, its points nearer than a grain is
    /// wide.
    fn hammock(s: &mut Solver) -> BodyId {
        let sheet = s.add_sheet(
            v(-0.3, 0.5, -0.3),
            v(0.6, 0.0, 0.0),
            v(0.0, 0.0, 0.6),
            [17, 17],
            &SheetOptions {
                density: 1.0,
                ..Default::default()
            },
        );
        s.pin_where(sheet, |p| p.x.abs() > 0.29 || p.z.abs() > 0.29);
        sheet
    }

    fn lowest(s: &Solver, body: BodyId) -> f32 {
        s.body_positions(body)
            .iter()
            .map(|p| p.y)
            .fold(f32::MAX, f32::min)
    }

    #[test]
    fn a_sheet_weighs_what_it_should_and_does_not_stretch() {
        let mut s = Solver::new(Options::default());
        let sheet = s.add_sheet(
            v(0.0, 1.0, 0.0),
            v(0.5, 0.0, 0.0),
            v(0.0, -0.5, 0.0),
            [11, 11],
            &SheetOptions::default(),
        );
        let r = s.body_range(sheet);
        let mass: f32 = r.clone().map(|i| s.mass(i)).sum();
        assert!((mass - 0.25 * 0.3).abs() < 1e-5, "{mass}");
        // Hung by its top edge, it hangs as long as it is.
        assert_eq!(s.pin_where(sheet, |p| p.y > 0.999), 11);
        for _ in 0..60 {
            s.step(1.0 / 60.0);
        }
        let low = lowest(&s, sheet);
        assert!((low - 0.5).abs() < 0.01, "{low}");
        // The pins have not moved.
        assert!(r
            .clone()
            .filter(|&i| s.is_pinned(i))
            .all(|i| s.positions()[i].y == 1.0));
    }

    /// A soft block dropped on a floor comes to rest on it, as large as it
    /// was.
    #[test]
    fn a_soft_block_lands_and_keeps_its_volume() {
        let mut s = Solver::new(Options {
            damping: 0.5,
            ..Default::default()
        });
        s.colliders.push(Collider::floor(0.0));
        let (lo, hi) = (v(-0.1, 0.2, -0.1), v(0.1, 0.4, 0.1));
        let body = s.add_solid(
            &block(lo, hi),
            lo - v(0.01, 0.01, 0.01),
            hi + v(0.06, 0.06, 0.06),
            &SolidOptions::default(),
        );
        assert!(
            s.body_range(body).len() >= 64,
            "{}",
            s.body_range(body).len()
        );
        let volume = |s: &Solver| -> f32 {
            s.tets
                .iter()
                .map(|t| tet_volume(t.p.map(|i| s.x[i as usize])))
                .sum()
        };
        let before = volume(&s);
        for _ in 0..90 {
            s.step(1.0 / 60.0);
        }
        let after = volume(&s);
        assert!(
            (after - before).abs() < 0.05 * before,
            "{after} against {before}"
        );
        let low = lowest(&s, body);
        assert!((low - 0.025).abs() < 0.01, "{low}");
        let speed = s
            .body_velocities(body)
            .iter()
            .map(|v| v.length())
            .fold(0.0, f32::max);
        assert!(speed < 0.2, "{speed}");
    }

    /// Liquid in a tank levels out at the depth its volume gives, at its
    /// rest density; sand let go the same way stands in a heap.
    #[test]
    fn liquid_levels_and_sand_heaps() {
        let settle = |kind: Kind| {
            let mut s = Solver::new(Options {
                damping: 2.0,
                viscosity: 0.1,
                ..Default::default()
            });
            s.colliders.push(Collider::Container {
                min: v(-0.3, 0.0, -0.1),
                max: v(0.3, 1.0, 0.1),
            });
            // A column 0.2 wide and 0.4 high in the middle of a tank 0.6 wide.
            let (lo, hi) = (v(-0.1, 0.0, -0.1), v(0.1, 0.4, 0.1));
            let body = match kind {
                Kind::Liquid => s.add_liquid(&|_| -1.0, lo, hi, 1000.0),
                _ => s.add_sand(&|_| -1.0, lo, hi, 1600.0),
            };
            assert_eq!(s.body_range(body).len(), 4 * 8 * 4);
            for _ in 0..150 {
                s.step(1.0 / 60.0);
            }
            for p in s.body_positions(body) {
                assert!(
                    p.x.abs() < 0.3 && p.z.abs() < 0.1 && p.y > 0.0 && p.y < 1.0,
                    "{p:?}"
                );
            }
            // How high it stands in the middle, and at the walls: twice
            // the mean height of what is there, which a few drops in the
            // air do not change.
            let top = |s: &Solver, f: &dyn Fn(f32) -> bool| {
                let y: Vec<f32> = s
                    .body_positions(body)
                    .iter()
                    .filter(|p| f(p.x))
                    .map(|p| p.y)
                    .collect();
                2.0 * y.iter().sum::<f32>() / y.len().max(1) as f32
            };
            // The share of it in the middle third of the tank.
            let n = s.body_range(body).len() as f32;
            let share = s
                .body_positions(body)
                .iter()
                .filter(|p| p.x.abs() < 0.1)
                .count() as f32
                / n;
            (
                top(&s, &|x| x.abs() < 0.1),
                top(&s, &|x| x.abs() > 0.2),
                share,
                s,
            )
        };
        let (mid, edge, share, liquid) = settle(Kind::Liquid);
        assert!(
            (share - 1.0 / 3.0).abs() < 0.07,
            "liquid: {share} of it in the middle"
        );
        // A third as deep as the column was high, give or take a particle.
        let depth = 0.4 / 3.0;
        assert!(
            (mid - depth).abs() < 0.04,
            "liquid: {mid} in the middle, {edge} at the walls"
        );
        assert!(
            (edge - depth).abs() < 0.04,
            "liquid: {edge} at the walls, {mid} in the middle"
        );
        // Nowhere much denser than at rest.
        let most = liquid.densities().iter().copied().fold(0.0, f32::max);
        assert!(most < 1.25, "{most}");
        let (mid, edge, share, _) = settle(Kind::Sand);
        assert!(share > 0.45, "sand: {share} of it in the middle");
        assert!(mid > edge, "sand: {mid} in the middle, {edge} at the walls");
    }

    /// Sand on a sheet: the sheet holds it up and sags under it.
    #[test]
    fn sand_weighs_a_sheet_down_and_stays_on_it() {
        let run = |with_sand: bool| {
            let mut s = Solver::new(Options {
                damping: 0.5,
                ..Default::default()
            });
            s.colliders.push(Collider::floor(0.0));
            let sheet = hammock(&mut s);
            let sand = with_sand.then(|| {
                // Sawdust: a grain ten times a point of the sheet.
                let (lo, hi) = (v(-0.1, 0.55, -0.1), v(0.1, 0.75, 0.1));
                s.add_sand(&|_| -1.0, lo, hi, 120.0)
            });
            for _ in 0..90 {
                s.step(1.0 / 60.0);
            }
            (lowest(&s, sheet), sand.map(|b| lowest(&s, b)), s, sheet)
        };
        let (empty, _, _, _) = run(false);
        let (loaded, sand, s, sheet) = run(true);
        let sand = sand.unwrap();
        // A kilogram on a third of one.
        assert!(
            loaded < empty - 0.015,
            "{loaded} with sand, {empty} without"
        );
        // None of it fell through: the lowest grain is on the sheet, well
        // above the floor.
        assert!(sand > loaded, "sand at {sand}, sheet at {loaded}");
        assert!(sand > 0.1, "sand at {sand}");
        // The sheet has not torn its edges' length out of all proportion.
        let stretched = s
            .distances
            .iter()
            .filter(|c| c.compliance == 0.0 && s.body[c.a as usize] as usize == sheet.0)
            .map(|c| (s.x[c.a as usize] - s.x[c.b as usize]).length() / c.rest)
            .fold(0.0, f32::max);
        assert!(stretched < 1.15, "{stretched}");
    }

    /// In a liquid, a light body rides higher than a heavy one.
    #[test]
    fn light_bodies_float_higher_than_heavy_ones() {
        let run = |density: f32| {
            let mut s = Solver::new(Options {
                damping: 1.0,
                ..Default::default()
            });
            s.colliders.push(Collider::Container {
                min: v(-0.2, 0.0, -0.2),
                max: v(0.2, 1.0, 0.2),
            });
            let water = s.add_liquid(&|_| -1.0, v(-0.2, 0.0, -0.2), v(0.2, 0.3, 0.2), 1000.0);
            let (lo, hi) = (v(-0.075, 0.1, -0.075), v(0.075, 0.25, 0.075));
            // Where the body is to be, the water makes room.
            let _ = water;
            let body = s.add_solid(
                &block(lo + v(0.0, 0.3, 0.0), hi + v(0.0, 0.3, 0.0)),
                lo + v(-0.001, 0.299, -0.001),
                hi + v(0.051, 0.351, 0.051),
                &SolidOptions {
                    density,
                    ..Default::default()
                },
            );
            for _ in 0..150 {
                s.step(1.0 / 60.0);
            }
            let surface = s
                .body_positions(water)
                .iter()
                .map(|p| p.y)
                .fold(0.0, f32::max);
            (s.centre(body).y, surface)
        };
        let (light, surface) = run(150.0);
        let (heavy, _) = run(4000.0);
        assert!(light > heavy + 0.08, "light at {light}, heavy at {heavy}");
        // The heavy one is on the bottom; the light one is up at the
        // surface.
        assert!(heavy < 0.15, "heavy at {heavy}");
        assert!(
            light > surface - 0.15,
            "light at {light}, surface at {surface}"
        );
    }

    /// Two bodies that meet in empty space have, between them, the momentum
    /// they had.
    #[test]
    fn a_collision_keeps_momentum() {
        let mut s = Solver::new(Options {
            gravity: Vector3::ZERO,
            damping: 0.0,
            ..Default::default()
        });
        let a = s.add_solid(
            &ball(v(-0.2, 0.0, 0.0), 0.1),
            v(-0.31, -0.11, -0.11),
            v(-0.05, 0.15, 0.15),
            &SolidOptions::default(),
        );
        let b = s.add_sand(
            &ball(v(0.2, 0.02, 0.0), 0.08),
            v(0.1, -0.1, -0.1),
            v(0.3, 0.1, 0.1),
            1600.0,
        );
        s.set_velocity(a, v(1.0, 0.0, 0.0));
        s.set_velocity(b, v(-0.5, 0.0, 0.0));
        let before = s.momentum();
        let apart = (s.centre(a) - s.centre(b)).length();
        for _ in 0..40 {
            s.step(1.0 / 60.0);
        }
        let after = s.momentum();
        assert!(
            (after - before).length() < 1e-3 * before.length().max(1.0),
            "{before:?} to {after:?}"
        );
        // They did meet: the solid is no longer moving as it was.
        let va = s
            .body_velocities(a)
            .iter()
            .fold(Vector3::ZERO, |x, y| x + *y)
            * (1.0 / s.body_range(a).len() as f32);
        assert!(va.x < 0.9, "{va:?}");
        assert!((s.centre(a) - s.centre(b)).length() < apart);
    }

    #[test]
    fn hair_goes_in_and_comes_back() {
        use crate::fur::strands::grow_strands;
        use crate::fur::FurGroom;
        let head = crate::geometries::SphereGeometry::new(0.5, 12, 8);
        let groom = FurGroom {
            length: 0.3,
            ..Default::default()
        };
        let mut hair = grow_strands(&head, &groom, 30, 6);
        let grown = hair.clone();
        let mut s = Solver::new(Options::default());
        // A little inside the scalp the roots are on.
        s.colliders.push(Collider::Sphere {
            centre: Vector3::ZERO,
            radius: 0.45,
        });
        let body = s.add_hair(&hair, &StrandOptions::default());
        assert_eq!(s.body_range(body).len(), 30 * 7);
        for _ in 0..30 {
            s.step(1.0 / 60.0);
        }
        s.write_hair(body, &mut hair);
        for i in 0..hair.count() {
            let (now, was) = (hair.strand(i), grown.strand(i));
            // Roots where they grew, strands as long as they grew, and none
            // of it inside the head.
            assert_eq!(now[0], was[0]);
            let len = |p: &[Vector3]| p.windows(2).map(|w| (w[1] - w[0]).length()).sum::<f32>();
            assert!((len(now) - len(was)).abs() < 0.03 * len(was));
            assert!(now[1..].iter().all(|p| p.length() > 0.45));
        }
        // It has hung: the tips are lower than they grew, on the whole.
        let tips = |h: &crate::fur::strands::HairStrands| {
            (0..h.count()).map(|i| h.strand(i)[6].y).sum::<f32>()
        };
        assert!(tips(&hair) < tips(&grown) - 0.5);
    }

    #[test]
    fn the_same_run_twice_is_the_same() {
        let run = || {
            let mut s = Solver::new(Options::default());
            s.colliders.push(Collider::floor(0.0));
            hammock(&mut s);
            s.add_sand(
                &ball(v(0.0, 0.7, 0.0), 0.1),
                v(-0.1, 0.6, -0.1),
                v(0.1, 0.8, 0.1),
                1600.0,
            );
            s.add_liquid(&|_| -1.0, v(-0.1, 0.9, -0.1), v(0.1, 1.0, 0.1), 1000.0);
            for _ in 0..20 {
                s.step(1.0 / 60.0);
            }
            s
        };
        let (a, b) = (run(), run());
        assert!(a.particle_count() > 200);
        assert_eq!(a.positions(), b.positions());
    }

    /// A strip hung by its top edge with a weight sewn into the bottom one.
    fn strip(tear: f32, load: f32) -> (Solver, BodyId) {
        let mut s = Solver::new(Options {
            substeps: 30,
            ..Default::default()
        });
        let sheet = s.add_sheet(
            v(-0.1, 1.0, 0.0),
            v(0.2, 0.0, 0.0),
            v(0.0, -0.4, 0.0),
            [6, 11],
            &SheetOptions {
                tear,
                density: 2.0,
                ..Default::default()
            },
        );
        s.pin_where(sheet, |p| p.y > 0.999);
        let r = s.body_range(sheet);
        let hem: Vec<usize> = r.clone().filter(|&i| s.x[i].y < 0.601).collect();
        assert_eq!(hem.len(), 6);
        for &i in &hem {
            s.set_mass(i, load / hem.len() as f32);
        }
        (s, sheet)
    }

    /// Cloth holds a weight it can bear and tears under one it cannot, at
    /// about the pull it was made for.
    #[test]
    fn cloth_tears_where_it_is_pulled_too_hard() {
        // 100 N/m across 0.2 m bears 20 N: two kilograms.
        let hem = |s: &Solver, sheet: BodyId| {
            let p = s.body_positions(sheet);
            p[p.len() - 6..].iter().map(|p| p.y).sum::<f32>() / 6.0
        };
        let (mut light, sheet) = strip(100.0, 0.5);
        let whole = light.triangles(sheet).len();
        assert_eq!(whole, 5 * 10 * 2);
        for _ in 0..60 {
            light.step(1.0 / 60.0);
        }
        assert_eq!(light.torn_edges(sheet), 0);
        assert_eq!(light.triangles(sheet).len(), whole);
        assert!(
            (hem(&light, sheet) - 0.6).abs() < 0.03,
            "{}",
            hem(&light, sheet)
        );

        let (mut heavy, sheet) = strip(100.0, 8.0);
        for _ in 0..60 {
            heavy.step(1.0 / 60.0);
        }
        assert!(heavy.torn_edges(sheet) >= 5, "{}", heavy.torn_edges(sheet));
        let left = heavy.triangles(sheet);
        assert!(left.len() < whole && !left.is_empty(), "{}", left.len());
        // No triangle left has a torn edge, and all are the body's own.
        let n = heavy.body_range(sheet).len() as u32;
        assert!(left.iter().flatten().all(|i| *i < n));
        // The weight has gone, and what it hung from still hangs.
        assert!(hem(&heavy, sheet) < 0.1, "{}", hem(&heavy, sheet));
        let top = heavy.body_positions(sheet)[..6]
            .iter()
            .map(|p| p.y)
            .sum::<f32>()
            / 6.0;
        assert!((top - 1.0).abs() < 1e-6);

        // The same weight on cloth that does not tear stays.
        let (mut strong, sheet) = strip(0.0, 8.0);
        for _ in 0..60 {
            strong.step(1.0 / 60.0);
        }
        assert_eq!(strong.torn_edges(sheet), 0);
        assert!(hem(&strong, sheet) > 0.45, "{}", hem(&strong, sheet));
    }

    /// A ball of cloth: an octahedron's faces cut `cuts` times and pushed
    /// out to a sphere.
    fn sphere(centre: Vector3, radius: f32, cuts: usize) -> (Vec<Vector3>, Vec<[u32; 3]>) {
        let mut pos = vec![
            v(1.0, 0.0, 0.0),
            v(-1.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(0.0, -1.0, 0.0),
            v(0.0, 0.0, 1.0),
            v(0.0, 0.0, -1.0),
        ];
        let mut tris: Vec<[u32; 3]> = vec![
            [0, 2, 4],
            [2, 1, 4],
            [1, 3, 4],
            [3, 0, 4],
            [2, 0, 5],
            [1, 2, 5],
            [3, 1, 5],
            [0, 3, 5],
        ];
        for _ in 0..cuts {
            let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
            let mut next = Vec::new();
            for t in &tris {
                let mut m = [0u32; 3];
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    m[k] = *mid.entry((a.min(b), a.max(b))).or_insert_with(|| {
                        pos.push((pos[a as usize] + pos[b as usize]).normalize());
                        pos.len() as u32 - 1
                    });
                }
                next.extend([
                    [t[0], m[0], m[2]],
                    [t[1], m[1], m[0]],
                    [t[2], m[2], m[1]],
                    m,
                ]);
            }
            tris = next;
        }
        (pos.iter().map(|p| centre + *p * radius).collect(), tris)
    }

    /// A ball dropped on the floor with a weight on it: full of air it
    /// keeps its volume, empty it goes flat; and a torn one lets go.
    #[test]
    fn an_inflated_cloth_keeps_its_volume() {
        // A heavy, floppy ball, so that its own weight is a load.
        let run = |pressure: Option<f32>, stretch: f32| {
            let mut s = Solver::new(Options {
                damping: 1.0,
                ..Default::default()
            });
            s.colliders.push(Collider::floor(0.0));
            let (pos, tris) = sphere(v(0.0, 0.25, 0.0), 0.2, 2);
            let ball = s.add_cloth(
                &pos,
                &tris,
                &SheetOptions {
                    density: 2.0,
                    stretch,
                    bend: 10.0,
                    ..Default::default()
                },
            );
            let from = s.volume(ball);
            if let Some(p) = pressure {
                assert!(s.inflate(ball, p, 0.0));
            }
            for _ in 0..90 {
                s.step(1.0 / 60.0);
            }
            (s.volume(ball) / from, from, s, ball)
        };
        let (full, from, s, ball) = run(Some(1.0), 0.05);
        // The faceted ball's own volume, outward.
        let round = 4.0 / 3.0 * std::f32::consts::PI * 0.2f32.powi(3);
        assert!(
            from > 0.85 * round && from < round,
            "{from} against {round}"
        );
        assert!((full - 1.0).abs() < 0.03, "{full}");
        // It is resting on the floor, not through it or in the air.
        let low = lowest(&s, ball);
        assert!(low > -0.01 && low < 0.06, "{low}");
        let (flat, _, _, _) = run(None, 0.05);
        assert!(flat < 0.8, "{flat}");
        // Cloth that gives blows up further; cloth that does not cannot.
        let (stiff, _, _, _) = run(Some(1.5), 0.0);
        let (soft, _, _, _) = run(Some(1.5), 1e-3);
        assert!(soft > 1.3 && soft < 1.55, "{soft}");
        assert!(stiff < soft, "{stiff} against {soft}");

        // Air pushes evenly: it does not move the ball about.
        let mut s = Solver::new(Options {
            gravity: Vector3::ZERO,
            ..Default::default()
        });
        let (pos, tris) = sphere(v(0.0, 0.0, 0.0), 0.2, 2);
        let ball = s.add_cloth(
            &pos,
            &tris,
            &SheetOptions {
                stretch: 1e-3,
                ..Default::default()
            },
        );
        s.inflate(ball, 2.0, 0.0);
        for _ in 0..20 {
            s.step(1.0 / 60.0);
        }
        assert!(s.volume(ball) > 1.5 * from);
        assert!(s.momentum().length() < 1e-4, "{:?}", s.momentum());
        assert!(s.centre(ball).length() < 1e-3);
        // Let down again.
        s.deflate(ball);
        // What is not a closed cloth has no air to hold.
        let sheet = s.add_sheet(
            v(2.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(0.0, 0.0, 1.0),
            [3, 3],
            &SheetOptions::default(),
        );
        assert!(!s.inflate(sheet, 1.0, 0.0));
        assert!(!s.inflate(BodyId(99), 1.0, 0.0));
        assert_eq!(s.volume(BodyId(99)), 0.0);
    }

    /// A balloon blown up past what its cloth bears bursts, and is then
    /// only cloth.
    #[test]
    fn a_balloon_bursts() {
        let mut s = Solver::new(Options {
            gravity: Vector3::ZERO,
            ..Default::default()
        });
        let (pos, tris) = sphere(v(0.0, 0.0, 0.0), 0.2, 2);
        // Edges of 6 to 10 cm that give a millimetre a newton and bear
        // 200 N/m: they go at about a fifth longer, which is the ball at
        // 1.2³ ≈ 1.7 times its volume.
        let ball = s.add_cloth(
            &pos,
            &tris,
            &SheetOptions {
                stretch: 1e-3,
                tear: 200.0,
                ..Default::default()
            },
        );
        let whole = s.triangles(ball).len();
        assert_eq!(whole, 8 * 16);
        let from = s.volume(ball);
        // Blown up slowly, it holds at a quarter more.
        for k in 1..=30 {
            assert!(s.inflate(ball, 1.0 + 0.25 * k as f32 / 30.0, 0.0));
            s.step(1.0 / 60.0);
        }
        for _ in 0..20 {
            s.step(1.0 / 60.0);
        }
        assert_eq!(s.torn_edges(ball), 0);
        // (A little under: the cloth pulls back, and has the last word.)
        let grown = s.volume(ball) / from;
        assert!(grown > 1.12 && grown < 1.26, "{grown}");
        // And goes somewhere before three times.
        let mut burst = 0.0;
        for k in 1..=120 {
            let p = 1.25 + 1.75 * k as f32 / 120.0;
            if !s.inflate(ball, p, 0.0) || s.torn_edges(ball) > 0 {
                break;
            }
            burst = p;
            s.step(1.0 / 60.0);
        }
        assert!(s.torn_edges(ball) > 0);
        assert!(burst > 1.4 && burst < 2.9, "{burst}");
        s.step(1.0 / 60.0);
        assert!(s.triangles(ball).len() < whole);
        assert!(s.bodies[ball.0].inflation.is_none());
        for _ in 0..30 {
            s.step(1.0 / 60.0);
        }
        assert!(s.positions().iter().all(|p| p.length() < 10.0));
    }

    #[test]
    fn odd_input_is_harmless() {
        let mut s = Solver::new(Options::default());
        s.step(1.0 / 60.0);
        // Triangles that are not triangles, and points of no use.
        let pts = [
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(9.0, 9.0, 9.0),
        ];
        let cloth = s.add_cloth(
            &pts,
            &[[0, 1, 2], [0, 0, 1], [0, 1, 7]],
            &SheetOptions::default(),
        );
        assert_eq!(s.body_range(cloth).len(), 3);
        let none = s.add_sand(&|_| 1.0, v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0), 1600.0);
        assert!(s.body_range(none).is_empty());
        let backwards = s.add_liquid(&|_| -1.0, v(1.0, 1.0, 1.0), v(0.0, 0.0, 0.0), 1000.0);
        assert!(s.body_range(backwards).is_empty());
        s.add_strands(&[vec![], vec![v(0.0, 2.0, 0.0)]], &StrandOptions::default());
        s.pin(99);
        s.unpin(99);
        s.step(f32::NAN);
        s.step(-1.0);
        s.step(1.0 / 60.0);
        assert!(s
            .positions()
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite()));
        assert!(s.body_range(BodyId(42)).is_empty());
        // Every collider says how far out a point is.
        let tank = Collider::Container {
            min: v(0.0, 0.0, 0.0),
            max: v(1.0, 1.0, 1.0),
        };
        assert!((tank.distance(v(0.5, 0.1, 0.5)).0 - 0.1).abs() < 1e-6);
        let solid = Collider::Box {
            min: v(0.0, 0.0, 0.0),
            max: v(1.0, 1.0, 1.0),
        };
        assert_eq!(solid.distance(v(0.5, 1.5, 0.5)), (0.5, v(0.0, 1.0, 0.0)));
        assert!((solid.distance(v(0.5, 0.9, 0.5)).0 + 0.1).abs() < 1e-6);
        let rod = Collider::Capsule {
            a: v(0.0, 0.0, 0.0),
            b: v(1.0, 0.0, 0.0),
            radius: 0.1,
        };
        assert!((rod.distance(v(0.5, 0.3, 0.0)).0 - 0.2).abs() < 1e-6);
    }
}
