//! Fire and smoke with no box round them: gas simulated only where there is
//! some.
//!
//! [`Fire`](crate::fire::Fire) fills a box with cells and works on all of
//! them, smoke or no smoke, and the smoke stops at the box's sides. Here the
//! cells come in bricks of 8³ that exist only where there is soot, fuel or
//! heat, and one brick further out for the air the gas pushes on. A plume
//! that climbs a hundred metres takes its bricks with it and lets go of the
//! ones it has left, so the cost is the plume's, not the sky's.
//!
//! The gas burns and moves by the same [`FireOptions`] and is fed by the
//! same [`Feed`] as the dense solver: fuel over its ignition point burns to
//! heat and soot and swells, hot gas rises, curls are wound up again, and
//! the pressure that keeps the gas from piling up is solved for — over the
//! bricks there are, with still air (or the wind) beyond them.
//!
//! What it gives up for that: the pressure is solved by plain conjugate
//! gradients and the gas is carried by a first-order scheme, so it is a
//! little softer than [`Fire`](crate::fire::Fire) at the same cell size; and
//! air that no smoke has reached is taken to be still, which a closed room
//! is not. For a fire in a box, use the box.
//!
//! ```
//! use threers::fire::{Feed, FireOptions};
//! use threers::sparse_fire::SparseFire;
//! use threers::Vector3;
//!
//! let mut fire = SparseFire::new(Vector3::ZERO, 0.1, FireOptions::default());
//! let burner = |p: Vector3| (p - Vector3::new(0.0, 0.2, 0.0)).length() - 0.2;
//! let (lo, hi) = (Vector3::new(-0.2, 0.0, -0.2), Vector3::new(0.2, 0.4, 0.2));
//! for _ in 0..10 {
//!     fire.feed(&burner, lo, hi, &Feed::flame(4.0), 1.0 / 30.0);
//!     fire.step(1.0 / 30.0);
//! }
//! assert!(fire.hottest() > 900.0);
//! // A handful of bricks, wherever the fire goes.
//! assert!(fire.active_bricks() < 200);
//! let file = fire.vdb();
//! assert!(file.grid("density").is_some());
//! ```

use std::collections::HashMap;
use std::sync::Arc;

use crate::fire::{Feed, FireOptions};
use crate::grid_volume::{GridVolume, VoxelGrid};
use crate::loaders::vdb::{VdbFile, VdbGrid, VdbVectorGrid};
use crate::math::{Matrix4, Vector3};

/// Cells along a brick's side.
const B: i32 = 8;
/// Cells in a brick.
const N: usize = 512;
/// A neighbour there is no brick for: open air.
const OPEN: u32 = u32::MAX;

#[derive(Clone)]
struct Brick {
    fuel: Box<[f32; N]>,
    /// Over that of the air around it.
    heat: Box<[f32; N]>,
    soot: Box<[f32; N]>,
    /// How much gas comes to be in each cell, as a share of it a second.
    swell: Box<[f32; N]>,
    /// Across each cell's lower wall, each way.
    speed: [Box<[f32; N]>; 3],
    solid: Box<[bool; N]>,
}

impl Brick {
    fn new(wind: [f32; 3]) -> Brick {
        Brick {
            fuel: Box::new([0.0; N]),
            heat: Box::new([0.0; N]),
            soot: Box::new([0.0; N]),
            swell: Box::new([0.0; N]),
            speed: [
                Box::new([wind[0]; N]),
                Box::new([wind[1]; N]),
                Box::new([wind[2]; N]),
            ],
            solid: Box::new([false; N]),
        }
    }
}

/// One of a brick's values.
#[derive(Clone, Copy)]
enum Part {
    Fuel,
    Heat,
    Soot,
    Speed(usize),
}

impl Part {
    fn of(self, b: &Brick) -> &[f32; N] {
        match self {
            Part::Fuel => &b.fuel,
            Part::Heat => &b.heat,
            Part::Soot => &b.soot,
            Part::Speed(a) => &b.speed[a],
        }
    }
}

fn local(c: [i32; 3]) -> usize {
    ((c[2] * B + c[1]) * B + c[0]) as usize
}

fn unlocal(i: usize) -> [i32; 3] {
    [(i % 8) as i32, (i / 8 % 8) as i32, (i / 64) as i32]
}

type Shape = Arc<dyn Fn(Vector3) -> f32 + Send + Sync>;

/// Gas, in the bricks that have some.
#[derive(Clone)]
pub struct SparseFire {
    pub options: FireOptions,
    /// A brick with no more soot or fuel than this in any cell, and nowhere
    /// more than [`Self::warm`] kelvin over the air, counts as empty and is
    /// let go.
    pub threshold: f32,
    /// How warm air with no smoke in it has to be to be worth simulating,
    /// in kelvin over the air round it.
    pub warm: f32,
    origin: Vector3,
    cell: f32,
    /// The bricks there are, in order, by their place in bricks.
    keys: Vec<[i32; 3]>,
    bricks: Vec<Brick>,
    index: HashMap<[i32; 3], u32>,
    /// For each cell, the six round it (low then high along x, y, z) as
    /// brick × 512 + cell, or [`OPEN`].
    round: Vec<[u32; 6]>,
    solids: Vec<Shape>,
    pressure: Vec<f32>,
}

impl std::fmt::Debug for SparseFire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SparseFire")
            .field("options", &self.options)
            .field("origin", &self.origin)
            .field("cell", &self.cell)
            .field("bricks", &self.keys.len())
            .field("solids", &self.solids.len())
            .finish()
    }
}

impl SparseFire {
    /// Still air everywhere, in cells of `cell`, the corner of one of them
    /// at `origin`. With [`FireOptions::floor`] the floor is at `origin`'s
    /// height.
    ///
    /// # Panics
    /// If the cells have no size.
    pub fn new(origin: Vector3, cell: f32, options: FireOptions) -> SparseFire {
        assert!(
            cell > 0.0 && cell.is_finite(),
            "a fire needs cells with some size"
        );
        SparseFire {
            options,
            threshold: 1e-3,
            warm: 15.0,
            origin,
            cell,
            keys: Vec::new(),
            bricks: Vec::new(),
            index: HashMap::new(),
            round: Vec::new(),
            solids: Vec::new(),
            pressure: Vec::new(),
        }
    }

    /// The size of a cell.
    pub fn cell(&self) -> f32 {
        self.cell
    }

    /// How many bricks of 8³ cells there are now.
    pub fn active_bricks(&self) -> usize {
        self.keys.len()
    }

    /// How many cells are being simulated now.
    pub fn active_cells(&self) -> usize {
        self.keys.len() * N
    }

    /// The middle of a cell.
    fn place(&self, c: [i32; 3]) -> Vector3 {
        self.origin
            + Vector3::new(c[0] as f32 + 0.5, c[1] as f32 + 0.5, c[2] as f32 + 0.5) * self.cell
    }

    /// The cell a point is in.
    fn cell_of(&self, p: Vector3) -> [i32; 3] {
        ((p - self.origin) * (1.0 / self.cell))
            .to_array()
            .map(|x| x.floor().clamp(-1e8, 1e8) as i32)
    }

    fn find(&self, c: [i32; 3]) -> Option<(usize, usize)> {
        let key = c.map(|x| x.div_euclid(B));
        let b = *self.index.get(&key)? as usize;
        Some((b, local(c.map(|x| x.rem_euclid(B)))))
    }

    fn is_solid_at(&self, c: [i32; 3]) -> bool {
        if self.options.floor && c[1] < 0 {
            return true;
        }
        let p = self.place(c);
        self.solids.iter().any(|s| s(p) < 0.0)
    }

    /// Makes the brick at `key` if there is none. The maps of neighbours
    /// are stale until [`Self::rebuild`].
    fn ensure(&mut self, key: [i32; 3]) -> bool {
        if self.index.contains_key(&key) {
            return false;
        }
        let mut brick = Brick::new(self.options.wind.to_array());
        for i in 0..N {
            let l = unlocal(i);
            brick.solid[i] = self.is_solid_at([0, 1, 2].map(|a| key[a] * B + l[a]));
        }
        self.index.insert(key, self.keys.len() as u32);
        self.keys.push(key);
        self.bricks.push(brick);
        true
    }

    /// Puts the bricks in order and works out each cell's neighbours.
    fn rebuild(&mut self) {
        let mut order: Vec<usize> = (0..self.keys.len()).collect();
        order.sort_by_key(|&i| self.keys[i]);
        let mut bricks: Vec<Option<Brick>> = std::mem::take(&mut self.bricks)
            .into_iter()
            .map(Some)
            .collect();
        self.bricks = order.iter().map(|&i| bricks[i].take().unwrap()).collect();
        self.keys = order.iter().map(|&i| self.keys[i]).collect();
        self.index = self
            .keys
            .iter()
            .enumerate()
            .map(|(i, k)| (*k, i as u32))
            .collect();
        self.round = vec![[OPEN; 6]; self.keys.len() * N];
        for (b, key) in self.keys.iter().enumerate() {
            // The six bricks round this one.
            let mut beside = [OPEN; 6];
            for a in 0..3 {
                for (s, d) in [(0, -1), (1, 1)] {
                    let mut k = *key;
                    k[a] += d;
                    if let Some(i) = self.index.get(&k) {
                        beside[a * 2 + s] = *i;
                    }
                }
            }
            for i in 0..N {
                let l = unlocal(i);
                for a in 0..3 {
                    for (s, d) in [(0usize, -1), (1, 1)] {
                        let mut m = l;
                        m[a] += d;
                        let to = if m[a] < 0 || m[a] >= B {
                            let other = beside[a * 2 + s];
                            if other == OPEN {
                                continue;
                            }
                            m[a] = m[a].rem_euclid(B);
                            other as usize
                        } else {
                            b
                        };
                        self.round[b * N + i][a * 2 + s] = (to * N + local(m)) as u32;
                    }
                }
            }
        }
        self.pressure = vec![0.0; self.keys.len() * N];
    }

    /// Whether a brick holds anything worth keeping.
    fn has_content(&self, b: &Brick) -> bool {
        let t = self.threshold;
        (0..N).any(|i| b.soot[i] > t || b.fuel[i] > t || b.heat[i] > self.warm)
    }

    /// Bricks where the gas is and one further out, and no others.
    fn activate(&mut self) {
        let content: Vec<[i32; 3]> = self
            .keys
            .iter()
            .zip(&self.bricks)
            .filter(|(_, b)| self.has_content(b))
            .map(|(k, _)| *k)
            .collect();
        let mut wanted: HashMap<[i32; 3], ()> = HashMap::new();
        for k in &content {
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let key = [k[0] + dx, k[1] + dy, k[2] + dz];
                        // Nothing is simulated under the floor.
                        if self.options.floor && key[1] < 0 {
                            continue;
                        }
                        wanted.insert(key, ());
                    }
                }
            }
        }
        let mut changed = false;
        let mut keep = Vec::with_capacity(self.keys.len());
        for k in &self.keys {
            keep.push(wanted.contains_key(k));
            changed |= !wanted.contains_key(k);
        }
        if changed {
            let mut k = keep.iter();
            self.keys.retain(|_| *k.next().unwrap());
            let mut k = keep.iter();
            self.bricks.retain(|_| *k.next().unwrap());
            self.index = self
                .keys
                .iter()
                .enumerate()
                .map(|(i, k)| (*k, i as u32))
                .collect();
        }
        let mut new: Vec<[i32; 3]> = wanted
            .keys()
            .filter(|k| !self.index.contains_key(*k))
            .copied()
            .collect();
        new.sort_unstable();
        for key in new {
            changed |= self.ensure(key);
        }
        if changed || self.round.len() != self.keys.len() * N {
            self.rebuild();
        }
    }

    /// Makes a solid of where a distance is below 0. Gas goes round it.
    pub fn block(&mut self, shape: impl Fn(Vector3) -> f32 + Send + Sync + 'static) {
        self.solids.push(Arc::new(shape));
        for b in 0..self.keys.len() {
            for i in 0..N {
                let l = unlocal(i);
                let c = [0, 1, 2].map(|a| self.keys[b][a] * B + l[a]);
                if self.is_solid_at(c) {
                    let brick = &mut self.bricks[b];
                    brick.solid[i] = true;
                    brick.fuel[i] = 0.0;
                    brick.heat[i] = 0.0;
                    brick.soot[i] = 0.0;
                }
            }
        }
        self.close();
    }

    /// Puts fuel, soot and heat where a distance is below 0, for `time`
    /// seconds. `lo` and `hi` are a box the shape is inside: only there is
    /// it looked for.
    pub fn feed(
        &mut self,
        shape: &dyn Fn(Vector3) -> f32,
        lo: Vector3,
        hi: Vector3,
        feed: &Feed,
        time: f32,
    ) {
        // A cell further out each way: cells the edge goes through get a
        // share.
        let first = self.cell_of(lo).map(|c| c - 1);
        let last = self.cell_of(hi).map(|c| c + 1);
        // Not the whole sky by mistake.
        let span: f64 = (0..3)
            .map(|a| (f64::from(last[a]) - f64::from(first[a])).max(-1.0) + 1.0)
            .product();
        if !(span > 0.0 && span <= f64::from(1 << 24)) {
            return;
        }
        let hot = feed.temperature - self.options.ambient;
        let mut made = false;
        let mut inside = Vec::new();
        for k in first[2]..=last[2] {
            for j in first[1]..=last[1] {
                for i in first[0]..=last[0] {
                    let c = [i, j, k];
                    let share = (0.5 - shape(self.place(c)) / self.cell).clamp(0.0, 1.0);
                    if share > 0.0 && !self.is_solid_at(c) {
                        made |= self.ensure(c.map(|x| x.div_euclid(B)));
                        inside.push((c, share));
                    }
                }
            }
        }
        if made {
            self.rebuild();
        }
        for (c, share) in &inside {
            let (b, i) = self.find(*c).unwrap();
            let brick = &mut self.bricks[b];
            brick.fuel[i] += feed.fuel * time * share;
            brick.soot[i] += feed.soot * time * share;
            brick.heat[i] = brick.heat[i].max(hot * share);
        }
        if let Some(v) = feed.velocity {
            let v = v.to_array();
            for (c, share) in &inside {
                for a in 0..3 {
                    // Both walls of the cell across each way.
                    let mut up = *c;
                    up[a] += 1;
                    for at in [*c, up] {
                        if let Some((b, i)) = self.find(at) {
                            let s = &mut self.bricks[b].speed[a][i];
                            *s += (v[a] - *s) * share;
                        }
                    }
                }
            }
        }
        if made {
            self.activate();
        }
        self.close();
    }

    /// Goes on by `time` seconds, in as many parts as it is fast.
    pub fn step(&mut self, time: f32) {
        if !(time > 0.0) || !time.is_finite() {
            return;
        }
        let mut left = time;
        for _ in 0..32 {
            if !(left > 0.0) {
                break;
            }
            self.activate();
            if self.keys.is_empty() {
                return;
            }
            let fast = self
                .bricks
                .iter()
                .flat_map(|b| b.speed.iter())
                .flat_map(|s| s.iter())
                .fold(0.0f32, |m, s| m.max(s.abs()));
            // No further than a few cells at a time — there is a brick of
            // air round the gas, and it must not be crossed in one go.
            let part = (3.0 * self.cell / fast.max(1e-6))
                .min(0.05)
                .max(time / 32.0);
            let part = if part > 0.7 * left { left } else { part };
            self.burn(part);
            self.push(part);
            self.project();
            self.carry(part);
            left -= part;
        }
        self.activate();
    }

    fn burn(&mut self, dt: f32) {
        let o = self.options;
        let share = 1.0 - (-o.burn * dt).exp();
        let top = (o.hottest - o.ambient).max(1.0);
        let keep = (-o.fade * dt).exp();
        for brick in &mut self.bricks {
            for n in 0..N {
                let (fuel, heat) = (&mut brick.fuel[n], &mut brick.heat[n]);
                let mut burnt = 0.0;
                if *heat + o.ambient > o.ignition && *fuel > 1e-6 {
                    burnt = *fuel * share;
                    *fuel -= burnt;
                    *heat = (*heat + o.heat * burnt).min(top.max(*heat));
                }
                brick.soot[n] = brick.soot[n] * keep + o.soot * burnt;
                brick.swell[n] = o.expansion * burnt / dt;
                if *heat > 0.0 {
                    // As the fourth power of how hot it is.
                    let c = 3.0 * o.cooling * dt / top.powi(4);
                    *heat = (heat.powi(-3) + c).powf(-1.0 / 3.0);
                }
            }
        }
    }

    /// The speed across the wall of cell `at` (brick × 512 + cell) on its
    /// `side` (low or high) along `a`.
    fn wall(&self, at: usize, a: usize, high: bool) -> f32 {
        if !high {
            return self.bricks[at / N].speed[a][at % N];
        }
        match self.round[at][a * 2 + 1] {
            OPEN => self.options.wind.to_array()[a],
            to => self.bricks[to as usize / N].speed[a][to as usize % N],
        }
    }

    /// The gas's velocity at the middle of a cell.
    fn middle(&self, at: usize) -> [f32; 3] {
        [0, 1, 2].map(|a| 0.5 * (self.wall(at, a, false) + self.wall(at, a, true)))
    }

    /// Hot gas up, soot down, and curls wound up again.
    fn push(&mut self, dt: f32) {
        let o = self.options;
        let total = self.keys.len() * N;
        let rise: Vec<f32> = (0..total)
            .map(|at| {
                let b = &self.bricks[at / N];
                let (heat, soot) = (b.heat[at % N], b.soot[at % N]);
                9.81 * o.lift * heat / (o.ambient + heat) - o.weight * soot
            })
            .collect();
        for at in 0..total {
            let below = self.round[at][2];
            let low = if below == OPEN {
                0.0
            } else {
                rise[below as usize]
            };
            self.bricks[at / N].speed[1][at % N] += 0.5 * (low + rise[at]) * dt;
        }
        if o.swirl > 0.0 {
            // Vorticity confinement (Steinhoff; Fedkiw, Stam and Jensen).
            let h = self.cell;
            let wind = o.wind.to_array();
            let mid: Vec<[f32; 3]> = (0..total).map(|at| self.middle(at)).collect();
            let of = |to: u32| if to == OPEN { wind } else { mid[to as usize] };
            let curl: Vec<Vector3> = (0..total)
                .map(|at| {
                    let r = &self.round[at];
                    // How part `of` changes along `by`.
                    let d = |part: usize, by: usize| {
                        (of(r[by * 2 + 1])[part] - of(r[by * 2])[part]) / (2.0 * h)
                    };
                    Vector3::new(d(2, 1) - d(1, 2), d(0, 2) - d(2, 0), d(1, 0) - d(0, 1))
                })
                .collect();
            let strong = |to: u32| {
                if to == OPEN {
                    0.0
                } else {
                    curl[to as usize].length()
                }
            };
            let force: Vec<[f32; 3]> = (0..total)
                .map(|at| {
                    let r = &self.round[at];
                    let to = Vector3::new(
                        strong(r[1]) - strong(r[0]),
                        strong(r[3]) - strong(r[2]),
                        strong(r[5]) - strong(r[4]),
                    );
                    let l = to.length();
                    if l > 1e-6 * h {
                        ((to * (1.0 / l)).cross(curl[at]) * (o.swirl * h)).to_array()
                    } else {
                        [0.0; 3]
                    }
                })
                .collect();
            for at in 0..total {
                for a in 0..3 {
                    let low = self.round[at][a * 2];
                    let other = if low == OPEN {
                        0.0
                    } else {
                        force[low as usize][a]
                    };
                    self.bricks[at / N].speed[a][at % N] += 0.5 * dt * (other + force[at][a]);
                }
            }
        }
        self.close();
    }

    /// Nothing goes through what is solid.
    fn close(&mut self) {
        if self.round.len() != self.keys.len() * N {
            return;
        }
        for at in 0..self.keys.len() * N {
            let solid = self.bricks[at / N].solid[at % N];
            for a in 0..3 {
                let low = self.round[at][a * 2];
                let shut = solid
                    || low != OPEN && self.bricks[low as usize / N].solid[low as usize % N]
                    // The floor, under the lowest bricks there can be.
                    || a == 1
                        && low == OPEN
                        && self.options.floor
                        && self.keys[at / N][1] == 0
                        && unlocal(at % N)[1] == 0;
                if shut {
                    self.bricks[at / N].speed[a][at % N] = 0.0;
                }
            }
        }
    }

    /// Takes the pressure off, so that no more gas goes into a cell than
    /// comes out, but for what comes to be there. Beyond the bricks the
    /// air is at rest: its pressure is 0.
    fn project(&mut self) {
        let total = self.keys.len() * N;
        let h = self.cell;
        let solid: Vec<bool> = (0..total)
            .map(|at| self.bricks[at / N].solid[at % N])
            .collect();
        // How many of each cell's walls are open; 0 for a solid cell, or one
        // shut in by solids.
        let floor = self.options.floor;
        let walls: Vec<f32> = (0..total)
            .map(|at| {
                if solid[at] {
                    return 0.0;
                }
                let mut open = 0.0;
                for (side, &to) in self.round[at].iter().enumerate() {
                    let shut = if to == OPEN {
                        side == 2 && floor && self.keys[at / N][1] == 0 && unlocal(at % N)[1] == 0
                    } else {
                        solid[to as usize]
                    };
                    open += f32::from(!shut);
                }
                open
            })
            .collect();
        let apply = |x: &[f32], out: &mut [f32]| {
            for at in 0..total {
                if walls[at] == 0.0 {
                    out[at] = 0.0;
                    continue;
                }
                let mut s = walls[at] * x[at];
                for &to in &self.round[at] {
                    if to != OPEN {
                        s -= x[to as usize];
                    }
                }
                out[at] = s;
            }
        };
        let mut b = vec![0.0f32; total];
        for at in 0..total {
            if walls[at] == 0.0 {
                continue;
            }
            let mut out = 0.0;
            for a in 0..3 {
                out += self.wall(at, a, true) - self.wall(at, a, false);
            }
            b[at] = self.bricks[at / N].swell[at % N] * h - out;
        }
        let dot = |a: &[f32], b: &[f32]| -> f64 {
            a.iter()
                .zip(b)
                .map(|(a, b)| f64::from(*a) * f64::from(*b))
                .sum()
        };
        let size = dot(&b, &b).sqrt();
        let mut x = std::mem::take(&mut self.pressure);
        if x.len() != total {
            x = vec![0.0; total];
        }
        for at in 0..total {
            if walls[at] == 0.0 {
                x[at] = 0.0;
            }
        }
        if size > 0.0 {
            // Conjugate gradients, each cell's own share taken off first.
            let mut q = vec![0.0f32; total];
            apply(&x, &mut q);
            let mut r: Vec<f32> = (0..total).map(|i| b[i] - q[i]).collect();
            let pre = |r: &[f32], z: &mut [f32]| {
                for i in 0..total {
                    z[i] = if walls[i] > 0.0 { r[i] / walls[i] } else { 0.0 };
                }
            };
            let mut z = vec![0.0f32; total];
            pre(&r, &mut z);
            let mut p = z.clone();
            let mut rz = dot(&r, &z);
            for _ in 0..200 {
                if dot(&r, &r).sqrt() <= 1e-4 * size {
                    break;
                }
                apply(&p, &mut q);
                let pq = dot(&p, &q);
                if !(pq > 0.0) {
                    break;
                }
                let a = (rz / pq) as f32;
                for i in 0..total {
                    x[i] += a * p[i];
                    r[i] -= a * q[i];
                }
                pre(&r, &mut z);
                let new = dot(&r, &z);
                let beta = (new / rz) as f32;
                rz = new;
                for i in 0..total {
                    p[i] = z[i] + beta * p[i];
                }
            }
        } else {
            x.fill(0.0);
        }
        for at in 0..total {
            if solid[at] {
                continue;
            }
            for a in 0..3 {
                let low = self.round[at][a * 2];
                let below = if low == OPEN {
                    0.0
                } else if solid[low as usize] {
                    continue;
                } else {
                    x[low as usize]
                };
                self.bricks[at / N].speed[a][at % N] -= x[at] - below;
            }
        }
        self.pressure = x;
        self.close();
    }

    /// One of the gas's values at `q`, in cells with 0 at the middle of
    /// cell 0, between the eight cells round it; `missing` where there is
    /// no brick.
    fn sample(&self, part: Part, q: [f32; 3], missing: f32) -> f32 {
        let base = q.map(|x| x.floor());
        let t = [0, 1, 2].map(|a| q[a] - base[a]);
        let c = base.map(|x| x.clamp(-1e8, 1e8) as i32);
        let l = c.map(|x| x.rem_euclid(B));
        let mut v = [missing; 8];
        if l.iter().all(|x| *x < B - 1) {
            // All eight in one brick.
            if let Some(&b) = self.index.get(&c.map(|x| x.div_euclid(B))) {
                let f = part.of(&self.bricks[b as usize]);
                for (k, slot) in v.iter_mut().enumerate() {
                    let d = [k & 1, (k >> 1) & 1, (k >> 2) & 1];
                    *slot = f[local([0, 1, 2].map(|a| l[a] + d[a] as i32))];
                }
            }
        } else {
            for (k, slot) in v.iter_mut().enumerate() {
                let d = [k & 1, (k >> 1) & 1, (k >> 2) & 1];
                if let Some((b, i)) = self.find([0, 1, 2].map(|a| c[a] + d[a] as i32)) {
                    *slot = part.of(&self.bricks[b])[i];
                }
            }
        }
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let low = mix(mix(v[0], v[1], t[0]), mix(v[2], v[3], t[0]), t[1]);
        let high = mix(mix(v[4], v[5], t[0]), mix(v[6], v[7], t[0]), t[1]);
        mix(low, high, t[2])
    }

    /// The gas's velocity at `q` (in cells, 0 at the middle of cell 0).
    fn speed_at(&self, q: [f32; 3]) -> [f32; 3] {
        let wind = self.options.wind.to_array();
        [0usize, 1, 2].map(|a| {
            // Each way's speed is on the walls across it, half a cell back.
            let mut p = q;
            p[a] += 0.5;
            self.sample(Part::Speed(a), p, wind[a])
        })
    }

    /// Everything goes along with the gas: each value from where the gas
    /// that is here now was.
    fn carry(&mut self, dt: f32) {
        let scale = dt / self.cell;
        let back = |s: &SparseFire, q: [f32; 3]| {
            let v = s.speed_at(q);
            let half = [0, 1, 2].map(|a| q[a] - 0.5 * scale * v[a]);
            let v = s.speed_at(half);
            [0, 1, 2].map(|a| q[a] - scale * v[a])
        };
        let mut new = self.bricks.clone();
        for (b, key) in self.keys.iter().enumerate() {
            let busy = {
                let old = &self.bricks[b];
                [0, 1, 2].map(|f| {
                    let g = [&old.fuel, &old.heat, &old.soot][f];
                    g.iter().any(|v| *v != 0.0)
                })
            };
            for i in 0..N {
                let l = unlocal(i);
                let c = [0, 1, 2].map(|a| (key[a] * B + l[a]) as f32);
                if self.bricks[b].solid[i] {
                    continue;
                }
                let from = back(self, c);
                // Only what could have come from somewhere: a brick and
                // the ones round it with none of a thing get none.
                let near = busy.iter().any(|b| *b) || self.near_content(b);
                if near {
                    new[b].fuel[i] = self.sample(Part::Fuel, from, 0.0).max(0.0);
                    new[b].heat[i] = self.sample(Part::Heat, from, 0.0).max(0.0);
                    new[b].soot[i] = self.sample(Part::Soot, from, 0.0).max(0.0);
                }
                for a in 0..3 {
                    let mut q = c;
                    q[a] -= 0.5;
                    let from = back(self, q);
                    let mut p = from;
                    p[a] += 0.5;
                    new[b].speed[a][i] =
                        self.sample(Part::Speed(a), p, self.options.wind.to_array()[a]);
                }
            }
        }
        self.bricks = new;
        self.close();
    }

    /// Whether any of the bricks round `b` holds fuel, heat or soot.
    fn near_content(&self, b: usize) -> bool {
        let key = self.keys[b];
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(&o) = self.index.get(&[key[0] + dx, key[1] + dy, key[2] + dz]) {
                        let o = &self.bricks[o as usize];
                        if (0..N).any(|i| o.soot[i] != 0.0 || o.fuel[i] != 0.0 || o.heat[i] != 0.0)
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    // ---- what it is now ---------------------------------------------------

    /// `p` in cells, 0 at the middle of cell 0.
    fn in_cells(&self, p: Vector3) -> [f32; 3] {
        ((p - self.origin) * (1.0 / self.cell))
            .to_array()
            .map(|x| x - 0.5)
    }

    /// The soot at a place.
    pub fn soot_at(&self, p: Vector3) -> f32 {
        self.sample(Part::Soot, self.in_cells(p), 0.0)
    }

    /// The temperature at a place, in kelvin.
    pub fn temperature_at(&self, p: Vector3) -> f32 {
        self.options.ambient + self.sample(Part::Heat, self.in_cells(p), 0.0)
    }

    /// How the gas moves at a place, in metres a second.
    pub fn velocity(&self, p: Vector3) -> Vector3 {
        let v = self.speed_at(self.in_cells(p));
        Vector3::new(v[0], v[1], v[2])
    }

    /// The hottest it is anywhere, in kelvin.
    pub fn hottest(&self) -> f32 {
        let heat = self.bricks.iter().flat_map(|b| b.heat.iter());
        self.options.ambient + heat.copied().fold(0.0, f32::max)
    }

    /// How much soot there is, as units times cubic metres.
    pub fn soot_total(&self) -> f32 {
        let sum: f64 = self
            .bricks
            .iter()
            .flat_map(|b| b.soot.iter())
            .map(|s| f64::from(*s))
            .sum();
        sum as f32 * self.cell.powi(3)
    }

    /// How much fuel is left, as units times cubic metres.
    pub fn fuel_left(&self) -> f32 {
        let sum: f32 = self.bricks.iter().flat_map(|b| b.fuel.iter()).sum();
        sum * self.cell.powi(3)
    }

    /// Where the soot is, on the whole: its centre.
    pub fn soot_centre(&self) -> Option<Vector3> {
        let (mut sum, mut total) = ([0.0f64; 3], 0.0f64);
        for (b, key) in self.keys.iter().enumerate() {
            for i in 0..N {
                let s = f64::from(self.bricks[b].soot[i]);
                if s > 0.0 {
                    let l = unlocal(i);
                    let p = self.place([0, 1, 2].map(|a| key[a] * B + l[a])).to_array();
                    for a in 0..3 {
                        sum[a] += s * f64::from(p[a]);
                    }
                    total += s;
                }
            }
        }
        (total > 0.0).then(|| {
            Vector3::new(
                (sum[0] / total) as f32,
                (sum[1] / total) as f32,
                (sum[2] / total) as f32,
            )
        })
    }

    /// The box the bricks fill: its first cell, and how many cells it is
    /// along each side.
    fn extent(&self) -> Option<([i32; 3], [usize; 3])> {
        let first = self.keys.first()?;
        let (mut lo, mut hi) = (*first, *first);
        for k in &self.keys {
            for a in 0..3 {
                lo[a] = lo[a].min(k[a]);
                hi[a] = hi[a].max(k[a]);
            }
        }
        Some((
            lo.map(|x| x * B),
            [0, 1, 2].map(|a| ((hi[a] - lo[a] + 1) * B) as usize),
        ))
    }

    /// The corners of the box the bricks fill.
    pub fn bounds(&self) -> Option<(Vector3, Vector3)> {
        let (lo, n) = self.extent()?;
        let at = |c: [f32; 3]| self.origin + Vector3::new(c[0], c[1], c[2]) * self.cell;
        Some((
            at(lo.map(|x| x as f32)),
            at([0, 1, 2].map(|a| lo[a] as f32 + n[a] as f32)),
        ))
    }

    /// One value for every cell of the box the bricks fill, x fastest.
    fn dense(&self, pick: &dyn Fn(&Brick, usize) -> f32, missing: f32) -> Vec<f32> {
        let Some((lo, n)) = self.extent() else {
            return Vec::new();
        };
        let mut out = vec![missing; n[0] * n[1] * n[2]];
        for (b, key) in self.keys.iter().enumerate() {
            for i in 0..N {
                let l = unlocal(i);
                let c = [0, 1, 2].map(|a| (key[a] * B + l[a] - lo[a]) as usize);
                out[(c[2] * n[1] + c[1]) * n[0] + c[0]] = pick(&self.bricks[b], i);
            }
        }
        out
    }

    /// What is seen of it, for [`Scene::volumes`](crate::Scene::volumes):
    /// smoke that takes `thick` off the light a metre where there is a unit
    /// of soot, and glows by its temperature. `None` while there is no gas.
    pub fn volume(&self, thick: f32) -> Option<GridVolume> {
        let (_, n) = self.extent()?;
        let (lo, hi) = self.bounds()?;
        let dims = n.map(|n| n as u32);
        let soot = VoxelGrid::new(dims, self.dense(&|b, i| b.soot[i], 0.0));
        let ambient = self.options.ambient;
        let heat = VoxelGrid::new(dims, self.dense(&|b, i| b.heat[i] + ambient, ambient));
        Some(
            GridVolume::new(soot, lo, hi, thick)
                .with_name("fire")
                .with_albedo(Vector3::new(0.35, 0.33, 0.31))
                .with_temperature(heat, 1.0),
        )
    }

    /// The gas as an OpenVDB file's grids, as other programs read a fire:
    /// `density` (the soot), `temperature` in kelvin, `fuel`, and `vel`, in
    /// metres a second. Only where there is gas: the file is as sparse as
    /// the simulation. [`VdbFile::write`] gives the bytes.
    pub fn vdb(&self) -> VdbFile {
        let Some((lo, n)) = self.extent() else {
            return VdbFile::default();
        };
        let dims = n.map(|n| n as u32);
        let h = self.cell;
        let to_world = Matrix4::translation(self.origin + Vector3::new(0.5, 0.5, 0.5) * h)
            .multiply(&Matrix4::scale(Vector3::new(h, h, h)));
        let ambient = self.options.ambient;
        let grid = |name: &str, values: &[f32], background: f32| {
            VdbGrid::from_dense(name, dims, values, lo, to_world, background)
                .with_class("fog volume")
        };
        let soot = self.dense(&|b, i| b.soot[i], 0.0);
        let mut speed = vec![[0.0f32; 3]; soot.len()];
        for (b, key) in self.keys.iter().enumerate() {
            for i in 0..N {
                let brick = &self.bricks[b];
                // Where nothing is, how the air moves is not worth keeping.
                if brick.soot[i] <= 0.0 && brick.heat[i] <= 0.0 && brick.fuel[i] <= 0.0 {
                    continue;
                }
                let l = unlocal(i);
                let c = [0, 1, 2].map(|a| (key[a] * B + l[a] - lo[a]) as usize);
                speed[(c[2] * n[1] + c[1]) * n[0] + c[0]] = self.middle(b * N + i);
            }
        }
        VdbFile {
            grids: vec![
                grid("density", &soot, 0.0),
                grid(
                    "temperature",
                    &self.dense(&|b, i| b.heat[i] + ambient, ambient),
                    ambient,
                ),
                grid("fuel", &self.dense(&|b, i| b.fuel[i], 0.0), 0.0),
            ],
            vector_grids: vec![VdbVectorGrid::from_dense(
                "vel", dims, &speed, lo, to_world, [0.0; 3],
            )
            .with_metadata("vector_type", "contravariant relative")],
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fire::Fire;

    fn v(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::new(x, y, z)
    }

    /// Smoke with nothing burning, and none of it fading.
    fn smoke() -> FireOptions {
        FireOptions {
            fade: 0.0,
            swirl: 0.0,
            ..Default::default()
        }
    }

    /// Inside one brick, so these are quick.
    fn puff(p: Vector3) -> f32 {
        (p - v(0.4, 0.45, 0.4)).length() - 0.25
    }

    const LO: Vector3 = Vector3 {
        x: 0.1,
        y: 0.1,
        z: 0.1,
    };
    const HI: Vector3 = Vector3 {
        x: 0.7,
        y: 0.8,
        z: 0.7,
    };

    #[test]
    fn bricks_are_only_where_the_gas_is() {
        let mut f = SparseFire::new(Vector3::ZERO, 0.1, smoke());
        assert_eq!(f.active_bricks(), 0);
        assert!(f.bounds().is_none() && f.volume(1.0).is_none());
        f.step(0.1);
        assert_eq!(f.active_bricks(), 0);
        f.feed(&puff, LO, HI, &Feed::smoke(2.0, 600.0), 0.5);
        // The puff is in the bricks round the origin over the floor, and
        // there is one more round those — but none under the floor.
        let n = f.active_bricks();
        assert!((8..=36).contains(&n), "{n}");
        assert!(f.keys.iter().all(|k| k[1] >= 0));
        assert!(f.soot_total() > 0.0);
        let (lo, hi) = f.bounds().unwrap();
        assert!(lo.y == 0.0 && hi.y <= 2.4 + 1e-5, "{lo:?} {hi:?}");
        // With nothing keeping it there, it is let go.
        for b in &mut f.bricks {
            b.soot.fill(0.0);
            b.heat.fill(0.0);
        }
        f.step(0.01);
        assert_eq!(f.active_bricks(), 0);
    }

    /// A hot puff rises out of the bricks it began in, and there is about
    /// as much soot at the end as at the start.
    #[test]
    fn a_hot_puff_rises() {
        let mut f = SparseFire::new(Vector3::ZERO, 0.1, smoke());
        f.feed(&puff, LO, HI, &Feed::smoke(2.0, 900.0), 0.5);
        let soot = f.soot_total();
        let from = f.soot_centre().unwrap();
        assert!(f.bounds().unwrap().1.y < 1.7);
        for _ in 0..20 {
            f.step(1.0 / 20.0);
        }
        let to = f.soot_centre().unwrap();
        assert!(to.y > from.y + 0.5, "from {from:?} to {to:?}");
        assert!((to.x - from.x).abs() < 0.1 && (to.z - from.z).abs() < 0.1);
        assert!(f.bounds().unwrap().1.y > 2.3, "{:?}", f.bounds());
        let now = f.soot_total();
        assert!((now - soot).abs() < 0.15 * soot, "{now} from {soot}");
    }

    /// Smoke carried off by a wind takes its bricks with it: those where it
    /// began are let go, and there are no more of them at the end.
    #[test]
    fn bricks_follow_smoke_in_a_wind() {
        let mut f = SparseFire::new(
            Vector3::ZERO,
            0.1,
            FireOptions {
                wind: v(4.0, 0.0, 0.0),
                weight: 0.0,
                ..smoke()
            },
        );
        // Cold smoke, a way off the floor.
        let cloud = |p: Vector3| (p - v(0.4, 2.0, 0.4)).length() - 0.25;
        f.feed(
            &cloud,
            v(0.1, 1.7, 0.1),
            v(0.7, 2.3, 0.7),
            &Feed::smoke(2.0, 293.0),
            0.5,
        );
        let first = f.active_bricks();
        assert_eq!(first, 27);
        let start = f.cell_of(v(0.4, 2.0, 0.4));
        assert!(f.find(start).is_some());
        let mut most = first;
        for _ in 0..16 {
            f.step(1.0 / 20.0);
            most = most.max(f.active_bricks());
        }
        // 0.8 s at 4 m/s.
        let c = f.soot_centre().unwrap();
        assert!((c.x - 3.6).abs() < 0.3, "{c:?}");
        assert!((c.y - 2.0).abs() < 0.1 && (c.z - 0.4).abs() < 0.1, "{c:?}");
        assert!(
            f.find(start).is_none(),
            "the bricks it left are still there"
        );
        assert!(most <= 2 * first, "{most} bricks from {first}");
        // A box from where it began to where it is would be far more.
        let (lo, hi) = f.bounds().unwrap();
        assert!(lo.x > 0.7, "{lo:?} {hi:?}");
    }

    /// Two fires far apart cost two fires, not the air between them.
    #[test]
    fn two_fires_far_apart_are_two_sets_of_bricks() {
        let mut f = SparseFire::new(Vector3::ZERO, 0.1, smoke());
        f.feed(&puff, LO, HI, &Feed::smoke(2.0, 600.0), 0.5);
        let one = f.active_bricks();
        let far = v(40.0, 0.0, 24.0);
        f.feed(
            &|p: Vector3| puff(p - far),
            LO + far,
            HI + far,
            &Feed::smoke(2.0, 600.0),
            0.5,
        );
        assert_eq!(f.active_bricks(), 2 * one);
        f.step(1.0 / 20.0);
        assert!(f.active_bricks() <= 3 * one);
        // The one box round both would be thousands of times the cells.
        let (lo, hi) = f.bounds().unwrap();
        let size = (hi - lo) * 10.0;
        let boxed = f64::from(size.x) * f64::from(size.y) * f64::from(size.z);
        assert!(
            boxed > 50.0 * f.active_cells() as f64,
            "{boxed} against {}",
            f.active_cells()
        );
        assert!(f.soot_at(far + v(0.4, 0.45, 0.4)) > 0.5);
        assert_eq!(f.soot_at(far * 0.5), 0.0);
    }

    /// The same puff in a box and without one goes the same way.
    #[test]
    fn it_agrees_with_the_dense_solver() {
        let mut sparse = SparseFire::new(v(-0.8, 0.0, -0.8), 0.1, smoke());
        let mut dense = Fire::new(v(-0.8, 0.0, -0.8), v(1.6, 3.2, 1.6), 0.1, smoke());
        let feed = Feed::smoke(2.0, 900.0);
        sparse.feed(&puff, LO, HI, &feed, 0.5);
        dense.feed(&puff, &feed, 0.5);
        let dense_centre = |d: &Fire| {
            let g = d.soot();
            let n = d.cells();
            let (mut sum, mut total) = (0.0f64, 0.0f64);
            for (i, s) in g.values.iter().enumerate() {
                let j = i / n[0] % n[1];
                sum += f64::from(*s) * (j as f64 + 0.5) * 0.1;
                total += f64::from(*s);
            }
            ((sum / total) as f32, total as f32 * 1e-3)
        };
        let (y0, soot0) = dense_centre(&dense);
        assert!((sparse.soot_centre().unwrap().y - y0).abs() < 1e-3);
        assert!((sparse.soot_total() - soot0).abs() < 1e-3 * soot0);
        for _ in 0..12 {
            sparse.step(1.0 / 20.0);
            dense.step(1.0 / 20.0);
        }
        let (y1, _) = dense_centre(&dense);
        let y = sparse.soot_centre().unwrap().y;
        let (rose, rose_dense) = (y - y0, y1 - y0);
        assert!(rose_dense > 0.2, "the dense one rose {rose_dense}");
        assert!(
            (rose - rose_dense).abs() < 0.3 * rose_dense,
            "{rose} against {rose_dense}"
        );
    }

    /// After the pressure is taken off, as much gas leaves each cell as
    /// comes into it.
    #[test]
    fn the_flow_neither_piles_up_nor_thins() {
        let mut f = SparseFire::new(Vector3::ZERO, 0.1, smoke());
        f.feed(&puff, LO, HI, &Feed::smoke(2.0, 900.0), 0.5);
        f.activate();
        f.burn(0.05);
        f.push(0.05);
        let flow = |f: &SparseFire| {
            let mut worst = 0.0f32;
            let mut speed = 0.0f32;
            for at in 0..f.keys.len() * N {
                if f.bricks[at / N].solid[at % N] {
                    continue;
                }
                let mut out = 0.0;
                for a in 0..3 {
                    out += f.wall(at, a, true) - f.wall(at, a, false);
                    speed = speed.max(f.wall(at, a, false).abs());
                }
                worst = worst.max(out.abs());
            }
            (worst, speed)
        };
        let (before, _) = flow(&f);
        f.project();
        let (after, speed) = flow(&f);
        assert!(before > 0.05, "{before}");
        assert!(speed > 0.05, "{speed}");
        assert!(after < 0.05 * before, "{after} from {before}");
    }

    #[test]
    fn fuel_burns_to_heat_and_soot() {
        let mut f = SparseFire::new(Vector3::ZERO, 0.1, FireOptions::default());
        let burner = |p: Vector3| (p - v(0.0, 0.2, 0.0)).length() - 0.2;
        let (lo, hi) = (v(-0.2, 0.0, -0.2), v(0.2, 0.4, 0.2));
        for _ in 0..10 {
            f.feed(&burner, lo, hi, &Feed::flame(4.0), 1.0 / 30.0);
            f.step(1.0 / 30.0);
        }
        assert!(
            f.hottest() > 900.0 && f.hottest() <= 2200.0 + 1.0,
            "{}",
            f.hottest()
        );
        assert!(f.soot_total() > 0.0);
        assert!(f.temperature_at(v(0.0, 0.25, 0.0)) > 600.0);
        assert!(f.velocity(v(0.0, 0.4, 0.0)).y > 0.1);
        // Far away the air is as it was.
        assert_eq!(f.temperature_at(v(50.0, 50.0, 50.0)), 293.0);
        assert_eq!(f.soot_at(v(50.0, 50.0, 50.0)), 0.0);
        assert_eq!(f.velocity(v(50.0, 50.0, 50.0)), Vector3::ZERO);
    }

    #[test]
    fn gas_goes_round_solids_and_stays_over_the_floor() {
        let mut f = SparseFire::new(Vector3::ZERO, 0.1, smoke());
        // A slab over the puff.
        let slab = |p: Vector3| {
            (p.y - 1.3)
                .abs()
                .max((p.x - 0.4).abs() - 0.6)
                .max((p.z - 0.4).abs() - 0.6)
                - 0.1
        };
        f.block(slab);
        f.feed(&puff, LO, HI, &Feed::smoke(2.0, 900.0), 0.5);
        for _ in 0..20 {
            f.step(1.0 / 20.0);
        }
        for (b, key) in f.keys.iter().enumerate() {
            assert!(key[1] >= 0);
            for i in 0..N {
                let l = unlocal(i);
                let p = f.place([0, 1, 2].map(|a| key[a] * B + l[a]));
                if slab(p) < 0.0 {
                    assert!(f.bricks[b].solid[i]);
                    assert_eq!(f.bricks[b].soot[i], 0.0, "soot in the slab at {p:?}");
                }
            }
        }
        // It has spread out under the slab, not gone through the middle.
        let c = f.soot_centre().unwrap();
        assert!(c.y < 1.3, "{c:?}");
    }

    #[test]
    fn the_file_is_as_sparse_as_the_gas() {
        let mut f = SparseFire::new(v(0.3, 0.0, -0.2), 0.1, smoke());
        f.feed(&puff, LO, HI, &Feed::smoke(2.0, 900.0), 0.5);
        for _ in 0..4 {
            f.step(1.0 / 20.0);
        }
        let back = VdbFile::parse(&f.vdb().write().unwrap()).unwrap();
        let density = back.grid("density").unwrap();
        let cells: usize = f
            .bricks
            .iter()
            .map(|b| b.soot.iter().filter(|s| **s != 0.0).count())
            .sum();
        assert_eq!(density.active_voxels() as usize, cells);
        // The same soot, in the same places.
        let p = f.soot_centre().unwrap();
        let (lo, n) = f.extent().unwrap();
        let hi = [0, 1, 2].map(|a| lo[a] + n[a] as i32 - 1);
        let dense = density.dense(lo, hi).unwrap();
        let total: f32 = dense.values.iter().sum::<f32>() * 1e-3;
        assert!((total - f.soot_total()).abs() < 1e-4 * total);
        let c = f.cell_of(p);
        let at = [0, 1, 2].map(|a| (c[a] - lo[a]) as usize);
        let here = dense.values[(at[2] * n[1] + at[1]) * n[0] + at[0]];
        assert_eq!(
            here,
            f.bricks[f.find(c).unwrap().0].soot[f.find(c).unwrap().1]
        );
        assert!(back.grid("temperature").unwrap().background == 293.0);
        assert!(back.vector_grid("vel").is_some());
        // And a volume to draw, over the same box.
        let volume = f.volume(8.0).unwrap();
        assert_eq!(volume.density.dims, n.map(|n| n as u32));
    }

    #[test]
    fn the_same_run_twice_is_the_same() {
        let run = || {
            let mut f = SparseFire::new(Vector3::ZERO, 0.1, FireOptions::default());
            for _ in 0..6 {
                f.feed(&puff, LO, HI, &Feed::flame(3.0), 1.0 / 20.0);
                f.step(1.0 / 20.0);
            }
            (f.keys.clone(), f.dense(&|b, i| b.soot[i], 0.0), f.hottest())
        };
        let (a, b) = (run(), run());
        assert!(!a.0.is_empty());
        assert_eq!(a, b);
    }

    #[test]
    fn odd_input_is_harmless() {
        let mut f = SparseFire::new(Vector3::ZERO, 0.1, smoke());
        f.step(f32::NAN);
        f.step(-1.0);
        // A box the size of the sky, or inside out, feeds nothing.
        f.feed(
            &|_| -1.0,
            v(-1e6, -1e6, -1e6),
            v(1e6, 1e6, 1e6),
            &Feed::smoke(1.0, 500.0),
            0.1,
        );
        f.feed(
            &|_| -1.0,
            v(1.0, 1.0, 1.0),
            v(0.0, 0.0, 0.0),
            &Feed::smoke(1.0, 500.0),
            0.1,
        );
        f.feed(&|_| f32::NAN, LO, HI, &Feed::smoke(1.0, 500.0), 0.1);
        assert_eq!(f.active_bricks(), 0);
        assert!(f.vdb().grids.is_empty());
        assert!(f.soot_centre().is_none());
    }
}
