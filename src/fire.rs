//! Fire, smoke and explosions: hot gas on a grid, with the fuel that burns in
//! it.
//!
//! Fuel hotter than its [`ignition`](FireOptions::ignition) burns. That gives
//! heat and soot and pushes the gas apart, hot gas rises and draws in air, and
//! what glows cools. Little fuel burning slowly is a campfire, much of it at
//! once an explosion; the rest is the same.
//!
//! [`Fire::volume`] gives the smoke and its heat as a [`GridVolume`], which the
//! path tracer lights and which glows by its temperature. Lengths are metres,
//! temperatures kelvin and times seconds.
//!
//! This solver runs on the CPU and is what the path tracer takes its volumes
//! from. For a fire to watch as it burns, `FluidSim3d::fire` (feature
//! `fluid`) does the same burning on the GPU, by the same [`FireOptions`],
//! and draws it.
//!
//! ```
//! use threers::fire::{Feed, Fire, FireOptions};
//! use threers::{Scene, Vector3};
//!
//! let (lo, hi) = (Vector3::new(-0.5, 0.0, -0.5), Vector3::new(0.5, 2.0, 0.5));
//! let mut fire = Fire::new(lo, hi, 0.1, FireOptions::default());
//! let burner = |p: Vector3| p.length() - 0.2;
//! for _ in 0..10 {
//!     fire.feed(&burner, &Feed::flame(4.0), 1.0 / 30.0);
//!     fire.step(1.0 / 30.0);
//! }
//! assert!(fire.hottest() > 900.0);
//! let mut scene = Scene::new();
//! scene.volumes.push(fire.volume(8.0));
//! ```

use crate::grid_volume::{GridVolume, VoxelGrid};
use crate::loaders::vdb::{VdbFile, VdbGrid, VdbVectorGrid};
use crate::math::{Matrix4, Vector3};
use crate::utils::parallel::{par_fill_chunks, par_map_range_coarse};

/// How a gas burns and moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FireOptions {
    /// Of the air around it.
    pub ambient: f32,
    /// How hot fuel has to be to burn.
    pub ignition: f32,
    /// The share of the fuel in one place that burns in a second, about.
    pub burn: f32,
    /// How much hotter a unit of fuel makes the gas it burns in.
    pub heat: f32,
    /// As hot as it gets.
    pub hottest: f32,
    /// How much soot a unit of fuel leaves.
    pub soot: f32,
    /// How many times its own volume of gas a unit of fuel makes: what throws
    /// an explosion apart.
    pub expansion: f32,
    /// How fast the hottest gas cools by glowing, in kelvin a second. Cooler
    /// gas does so much more slowly.
    pub cooling: f32,
    /// How strongly hot gas rises; 1 is as much as it does.
    pub lift: f32,
    /// How much soot weighs it down, in m/s² for a unit.
    pub weight: f32,
    /// How much of the curls that a grid smears out is put back, 0 to 1.
    pub swirl: f32,
    /// The share of the smoke that fades in a second.
    pub fade: f32,
    /// The air's own movement, which the gas takes on at the sides.
    pub wind: Vector3,
    /// Whether the bottom is a floor. The other sides are open.
    pub floor: bool,
}

impl Default for FireOptions {
    fn default() -> Self {
        FireOptions {
            ambient: 293.0,
            ignition: 550.0,
            burn: 6.0,
            heat: 1800.0,
            hottest: 2200.0,
            soot: 0.6,
            expansion: 2.0,
            cooling: 1500.0,
            lift: 1.0,
            weight: 0.3,
            swirl: 0.35,
            fade: 0.15,
            wind: Vector3::ZERO,
            floor: true,
        }
    }
}

impl FireOptions {
    /// One that goes off at once, into a dark cloud.
    pub fn explosion() -> FireOptions {
        FireOptions {
            burn: 18.0,
            expansion: 14.0,
            soot: 1.2,
            cooling: 1100.0,
            swirl: 0.6,
            ..FireOptions::default()
        }
    }
}

/// What [`Fire::feed`] puts in a place, each a second.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Feed {
    pub fuel: f32,
    pub soot: f32,
    /// How hot the gas is made there, at once.
    pub temperature: f32,
    /// How fast the gas is made to go there.
    pub velocity: Option<Vector3>,
}

impl Feed {
    /// Burning fuel.
    pub fn flame(fuel: f32) -> Feed {
        Feed {
            fuel,
            temperature: 1200.0,
            ..Feed::default()
        }
    }

    /// Smoke with no fire.
    pub fn smoke(soot: f32, temperature: f32) -> Feed {
        Feed {
            soot,
            temperature,
            ..Feed::default()
        }
    }
}

/// Values along a grid's three sides.
#[derive(Debug, Clone)]
struct Grid {
    n: [usize; 3],
    of: Vec<f32>,
}

impl Grid {
    fn new(n: [usize; 3]) -> Grid {
        Grid {
            n,
            of: vec![0.0; n[0] * n[1] * n[2]],
        }
    }

    fn id(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.n[1] + j) * self.n[0] + i
    }

    /// Each value from its place, a layer at a time.
    fn fill(&mut self, f: impl Fn(usize, usize, usize) -> f32 + Sync + Send) {
        let [w, h, _] = self.n;
        par_fill_chunks(&mut self.of, w * h, |k, layer| {
            for (j, row) in layer.chunks_mut(w).enumerate() {
                for (i, v) in row.iter_mut().enumerate() {
                    *v = f(i, j, k);
                }
            }
        });
    }

    /// The eight values round a place, and its shares between them.
    fn corners(&self, p: [f32; 3]) -> ([f32; 8], [f32; 3]) {
        let (mut i, mut t) = ([0usize; 3], [0.0f32; 3]);
        for a in 0..3 {
            let x = p[a].clamp(0.0, (self.n[a] - 1) as f32);
            i[a] = (x as usize).min(self.n[a].saturating_sub(2));
            t[a] = x - i[a] as f32;
        }
        let step = |a: usize| usize::from(self.n[a] > 1);
        let c = [0, 1, 2, 3, 4, 5, 6, 7].map(|m| {
            self.of[self.id(
                i[0] + (m & 1) * step(0),
                i[1] + (m >> 1 & 1) * step(1),
                i[2] + (m >> 2) * step(2),
            )]
        });
        (c, t)
    }

    fn at(&self, p: [f32; 3]) -> f32 {
        let (c, t) = self.corners(p);
        mix(c, t)
    }
}

fn mix(c: [f32; 8], t: [f32; 3]) -> f32 {
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let low = l(l(c[0], c[1], t[0]), l(c[2], c[3], t[0]), t[1]);
    let high = l(l(c[4], c[5], t[0]), l(c[6], c[7], t[0]), t[1]);
    l(low, high, t[2])
}

/// A box of gas.
#[derive(Debug, Clone)]
pub struct Fire {
    pub options: FireOptions,
    lo: Vector3,
    cell: f32,
    n: [usize; 3],
    fuel: Grid,
    /// Over that of the air around it.
    heat: Grid,
    soot: Grid,
    /// Across the walls between cells: each has one more along its own way.
    speed: [Grid; 3],
    solid: Vec<bool>,
    /// How much gas comes to be in each cell, as a share of it a second.
    swell: Grid,
    pressure: Grid,
    levels: Vec<Level>,
}

impl Fire {
    /// Still air in a box from `lo` to `hi`, in cells of `cell`.
    ///
    /// # Panics
    /// If the box or the cells have no size, or there are over 2²⁸ of them.
    pub fn new(lo: Vector3, hi: Vector3, cell: f32, options: FireOptions) -> Fire {
        let size = (hi - lo).to_array();
        assert!(
            cell > 0.0 && size.iter().all(|s| *s > 0.0),
            "a fire needs a box with some size"
        );
        let n = size.map(|s| ((s / cell).round() as usize).max(2));
        assert!(
            n.iter().map(|&n| n as f64).product::<f64>() < f64::from(1 << 28),
            "too many cells: {n:?}"
        );
        let along = |a: usize| {
            let mut m = n;
            m[a] += 1;
            Grid::new(m)
        };
        let mut fire = Fire {
            options,
            lo,
            cell,
            n,
            fuel: Grid::new(n),
            heat: Grid::new(n),
            soot: Grid::new(n),
            speed: [along(0), along(1), along(2)],
            solid: vec![false; n[0] * n[1] * n[2]],
            swell: Grid::new(n),
            pressure: Grid::new(n),
            levels: Vec::new(),
        };
        let wind = options.wind.to_array();
        for (s, w) in fire.speed.iter_mut().zip(wind) {
            s.of.fill(w);
        }
        fire.close();
        fire
    }

    /// How many cells it has along each side.
    pub fn cells(&self) -> [usize; 3] {
        self.n
    }

    fn place(&self, i: usize, j: usize, k: usize) -> Vector3 {
        let c = |i: usize| (i as f32 + 0.5) * self.cell;
        self.lo + Vector3::new(c(i), c(j), c(k))
    }

    /// Makes a solid of where a distance is below 0. Gas goes round it.
    pub fn block(&mut self, shape: &dyn Fn(Vector3) -> f32) {
        let [w, h, _] = self.n;
        for n in 0..self.solid.len() {
            let p = self.place(n % w, n / w % h, n / (w * h));
            if shape(p) < 0.0 {
                self.solid[n] = true;
                for g in [&mut self.fuel, &mut self.heat, &mut self.soot] {
                    g.of[n] = 0.0;
                }
            }
        }
        self.levels.clear();
        self.close();
    }

    /// Puts fuel, soot and heat where a distance is below 0, for `time`
    /// seconds.
    pub fn feed(&mut self, shape: &dyn Fn(Vector3) -> f32, feed: &Feed, time: f32) {
        let [w, h, _] = self.n;
        let hot = feed.temperature - self.options.ambient;
        for n in 0..self.solid.len() {
            let c = [n % w, n / w % h, n / (w * h)];
            if self.solid[n] {
                continue;
            }
            // Cells the edge goes through get a share.
            let share = (0.5 - shape(self.place(c[0], c[1], c[2])) / self.cell).clamp(0.0, 1.0);
            if share <= 0.0 {
                continue;
            }
            self.fuel.of[n] += feed.fuel * time * share;
            self.soot.of[n] += feed.soot * time * share;
            self.heat.of[n] = self.heat.of[n].max(hot * share);
            if let Some(v) = feed.velocity {
                for (a, v) in v.to_array().into_iter().enumerate() {
                    for up in 0..2 {
                        let mut d = c;
                        d[a] += up;
                        let i = self.speed[a].id(d[0], d[1], d[2]);
                        let s = &mut self.speed[a].of[i];
                        *s += (v - *s) * share;
                    }
                }
            }
        }
        self.close();
    }

    /// Goes on by `time` seconds, in as many parts as it is fast.
    pub fn step(&mut self, time: f32) {
        let mut left = time;
        for _ in 0..32 {
            if !(left > 0.0) {
                break;
            }
            let fast = self.speed.iter().flat_map(|g| &g.of);
            let fast = fast.fold(0.0f32, |m, s| m.max(s.abs()));
            // No further than a few cells at a time, nor so long that what
            // burns takes it by surprise.
            let part = (3.0 * self.cell / fast.max(1e-6))
                .min(0.05)
                .max(time / 32.0);
            let part = if part > 0.7 * left { left } else { part };
            self.part(part);
            left -= part;
        }
    }

    fn part(&mut self, dt: f32) {
        self.burn(dt);
        self.push(dt);
        self.project(dt);
        self.carry(dt);
    }

    fn burn(&mut self, dt: f32) {
        let o = self.options;
        let share = 1.0 - (-o.burn * dt).exp();
        let top = (o.hottest - o.ambient).max(1.0);
        let keep = (-o.fade * dt).exp();
        for n in 0..self.solid.len() {
            let (fuel, heat) = (&mut self.fuel.of[n], &mut self.heat.of[n]);
            let mut burnt = 0.0;
            if *heat + o.ambient > o.ignition && *fuel > 1e-6 {
                burnt = *fuel * share;
                *fuel -= burnt;
                *heat = (*heat + o.heat * burnt).min(top.max(*heat));
            }
            self.soot.of[n] = self.soot.of[n] * keep + o.soot * burnt;
            self.swell.of[n] = o.expansion * burnt / dt;
            if *heat > 0.0 {
                // As the fourth power of how hot it is.
                let c = 3.0 * o.cooling * dt / top.powi(4);
                *heat = (heat.powi(-3) + c).powf(-1.0 / 3.0);
            }
        }
    }

    /// Hot gas up, soot down, and curls wound up again.
    fn push(&mut self, dt: f32) {
        let o = self.options;
        let n = self.n;
        let (heat, soot) = (&self.heat, &self.soot);
        let rise = |i: usize, j: usize, k: usize| {
            let c = heat.id(i, j, k);
            9.81 * o.lift * heat.of[c] / (o.ambient + heat.of[c]) - o.weight * soot.of[c]
        };
        let [w, _, _] = n;
        let old = &self.speed[1];
        let mut new = Grid::new(old.n);
        new.fill(|i, j, k| {
            let low = rise(i, j.saturating_sub(1), k);
            let high = rise(i, j.min(n[1] - 1), k);
            old.of[old.id(i, j, k)] + 0.5 * (low + high) * dt
        });
        self.speed[1] = new;
        if o.swirl > 0.0 {
            // Vorticity confinement (Steinhoff; Fedkiw, Stam and Jensen).
            let speed = &self.speed;
            let h = self.cell;
            let mid = |a: usize, c: [usize; 3]| {
                let mut d = c;
                d[a] += 1;
                let g = &speed[a];
                0.5 * (g.of[g.id(c[0], c[1], c[2])] + g.of[g.id(d[0], d[1], d[2])])
            };
            let slope = |f: &dyn Fn([usize; 3]) -> f32, a: usize, c: [usize; 3]| {
                let (mut l, mut r) = (c, c);
                l[a] = l[a].saturating_sub(1);
                r[a] = (r[a] + 1).min(n[a] - 1);
                (f(r) - f(l)) / ((r[a] - l[a]).max(1) as f32 * h)
            };
            let curl = par_map_range_coarse(n[2], |k| {
                let mut out = Vec::with_capacity(n[0] * n[1]);
                for j in 0..n[1] {
                    for i in 0..n[0] {
                        let c = [i, j, k];
                        let d = |of: usize, by: usize| slope(&|c| mid(of, c), by, c);
                        out.push(Vector3::new(
                            d(2, 1) - d(1, 2),
                            d(0, 2) - d(2, 0),
                            d(1, 0) - d(0, 1),
                        ));
                    }
                }
                out
            });
            let curl: Vec<Vector3> = curl.into_iter().flatten().collect();
            let id = |c: [usize; 3]| (c[2] * n[1] + c[1]) * w + c[0];
            let force = par_map_range_coarse(n[2], |k| {
                let mut out = Vec::with_capacity(n[0] * n[1]);
                for j in 0..n[1] {
                    for i in 0..n[0] {
                        let c = [i, j, k];
                        let strong = |c: [usize; 3]| curl[id(c)].length();
                        let to = Vector3::new(
                            slope(&strong, 0, c),
                            slope(&strong, 1, c),
                            slope(&strong, 2, c),
                        );
                        let l = to.length();
                        out.push(if l > 1e-6 {
                            (to * (1.0 / l)).cross(curl[id(c)]) * (o.swirl * h)
                        } else {
                            Vector3::ZERO
                        });
                    }
                }
                out
            });
            let force: Vec<[f32; 3]> = force.into_iter().flatten().map(|f| f.to_array()).collect();
            for a in 0..3 {
                let old = &self.speed[a];
                let mut new = Grid::new(old.n);
                new.fill(|i, j, k| {
                    let c = [i, j, k];
                    let (mut l, mut r) = (c, c);
                    l[a] = l[a].saturating_sub(1);
                    r[a] = r[a].min(n[a] - 1);
                    old.of[old.id(i, j, k)] + 0.5 * dt * (force[id(l)][a] + force[id(r)][a])
                });
                self.speed[a] = new;
            }
        }
        self.close();
    }

    /// Nothing goes through what is solid.
    fn close(&mut self) {
        let [w, h, _] = self.n;
        for a in 0..3 {
            let g = &mut self.speed[a];
            let [m, l, _] = g.n;
            for (x, s) in g.of.iter_mut().enumerate() {
                let c = [x % m, x / m % l, x / (m * l)];
                let solid = |c: [usize; 3]| self.solid[(c[2] * h + c[1]) * w + c[0]];
                let mut low = c;
                low[a] = low[a].wrapping_sub(1);
                let shut = c[a] > 0 && solid(low) || c[a] < self.n[a] && solid(c);
                if shut || a == 1 && c[1] == 0 && self.options.floor {
                    *s = 0.0;
                }
            }
        }
    }

    /// Takes the pressure off, so that no more gas goes into a cell than comes
    /// out, but for what comes to be there.
    fn project(&mut self, _dt: f32) {
        let floor = self.options.floor;
        if self.levels.is_empty() {
            self.levels = Level::all(self.n, &self.solid, floor);
        }
        let h = self.cell;
        let (speed, swell) = (&self.speed, &self.swell);
        let mut b = Grid::new(self.n);
        let solid = &self.solid;
        b.fill(|i, j, k| {
            if solid[swell.id(i, j, k)] {
                return 0.0;
            }
            let c = [i, j, k];
            let mut out = 0.0;
            for a in 0..3 {
                let mut d = c;
                d[a] += 1;
                let g = &speed[a];
                out += g.of[g.id(d[0], d[1], d[2])] - g.of[g.id(c[0], c[1], c[2])];
            }
            swell.of[swell.id(i, j, k)] * h - out
        });
        solve(&self.levels, &b.of, &mut self.pressure.of);
        let p = &self.pressure;
        let n = self.n;
        for a in 0..3 {
            let old = &self.speed[a];
            let mut new = Grid::new(old.n);
            new.fill(|i, j, k| {
                let c = [i, j, k];
                let mut l = c;
                l[a] = l[a].wrapping_sub(1);
                // Outside there is none.
                let low = (c[a] > 0).then(|| p.id(l[0], l[1], l[2]));
                let high = (c[a] < n[a]).then(|| p.id(i, j, k));
                let shut = |c: Option<usize>| c.is_some_and(|c| solid[c]);
                if shut(low) || shut(high) || a == 1 && j == 0 && floor {
                    return 0.0;
                }
                let of = |c: Option<usize>| c.map_or(0.0, |c| p.of[c]);
                old.of[old.id(i, j, k)] - (of(high) - of(low))
            });
            self.speed[a] = new;
        }
    }

    /// Takes everything along with the gas.
    fn carry(&mut self, dt: f32) {
        let (h, n) = (self.cell, self.n);
        let wind = self.options.wind.to_array();
        let speed = self.speed.clone();
        // All in cells, 0 at the middle of the first.
        let way = |p: [f32; 3]| {
            [0, 1, 2].map(|a| {
                let mut q = p;
                q[a] += 0.5;
                speed[a].at(q) * dt / h
            })
        };
        let back = |p: [f32; 3], sign: f32| {
            let v = way(p);
            let half = [0, 1, 2].map(|a| p[a] - 0.5 * sign * v[a]);
            let v = way(half);
            [0, 1, 2].map(|a| p[a] - sign * v[a])
        };
        let outside = |p: [f32; 3]| (0..3).any(|a| p[a] < -0.5 || p[a] > n[a] as f32 - 0.5);
        // Each from where the gas was, and what that loses there and back put
        // back (MacCormack), but not beyond what was round it.
        for g in [&mut self.fuel, &mut self.heat, &mut self.soot] {
            if g.of.iter().all(|v| *v == 0.0) {
                continue;
            }
            let old = g.clone();
            let mut first = Grid::new(n);
            first.fill(|i, j, k| {
                let p = back([i, j, k].map(|c| c as f32), 1.0);
                if outside(p) {
                    0.0
                } else {
                    old.at(p)
                }
            });
            let solid = &self.solid;
            g.fill(|i, j, k| {
                let c = old.id(i, j, k);
                if solid[c] {
                    return 0.0;
                }
                let at = [i, j, k].map(|c| c as f32);
                let p = back(at, 1.0);
                if outside(p) {
                    return 0.0;
                }
                let (round, _) = old.corners(p);
                let (lo, hi) = round
                    .iter()
                    .fold((f32::MAX, f32::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
                let again = first.at(back(at, -1.0));
                (first.of[c] + 0.5 * (old.of[c] - again)).clamp(lo, hi)
            });
        }
        for a in 0..3 {
            let old = &speed[a];
            let g = &mut self.speed[a];
            g.fill(|i, j, k| {
                let mut p = [i, j, k].map(|c| c as f32);
                p[a] -= 0.5;
                let mut q = back(p, 1.0);
                if outside(q) && a != 1 {
                    return wind[a];
                }
                q[a] += 0.5;
                old.at(q)
            });
        }
        self.close();
    }

    /// The temperature of the hottest place, in kelvin.
    pub fn hottest(&self) -> f32 {
        self.options.ambient + self.heat.of.iter().copied().fold(0.0, f32::max)
    }

    /// How much fuel is left, as units times cubic metres.
    pub fn fuel_left(&self) -> f32 {
        self.fuel.of.iter().sum::<f32>() * self.cell.powi(3)
    }

    /// The soot in each cell.
    pub fn soot(&self) -> VoxelGrid {
        VoxelGrid::new(self.n.map(|n| n as u32), self.soot.of.clone())
    }

    /// The temperature of each cell, in kelvin.
    pub fn temperature(&self) -> VoxelGrid {
        let of = self.heat.of.iter().map(|h| h + self.options.ambient);
        VoxelGrid::new(self.n.map(|n| n as u32), of.collect())
    }

    /// How the gas moves at a place, in metres a second.
    pub fn velocity(&self, p: Vector3) -> Vector3 {
        let p = ((p - self.lo) * (1.0 / self.cell)).to_array();
        let v = [0, 1, 2].map(|a| {
            let mut q = p.map(|c| c - 0.5);
            q[a] += 0.5;
            self.speed[a].at(q)
        });
        Vector3::new(v[0], v[1], v[2])
    }

    /// What is seen of it, for [`Scene::volumes`](crate::Scene::volumes):
    /// smoke that takes `thick` off the light a metre where there is a unit of
    /// soot, and glows by its temperature.
    pub fn volume(&self, thick: f32) -> GridVolume {
        let size = self.n.map(|n| n as f32 * self.cell);
        let hi = self.lo + Vector3::new(size[0], size[1], size[2]);
        GridVolume::new(self.soot(), self.lo, hi, thick)
            .with_name("fire")
            .with_albedo(Vector3::new(0.35, 0.33, 0.31))
            .with_temperature(self.temperature(), 1.0)
    }

    /// The gas as an OpenVDB file's grids, as other programs read a fire:
    /// `density` (the soot), `temperature` in kelvin (the air's where
    /// nothing burns, so only what is hot is kept), `fuel`, and `vel`, how
    /// the gas moves at the middle of each cell in metres a second.
    /// [`VdbFile::write`] gives the bytes.
    pub fn vdb(&self) -> VdbFile {
        let dims = self.n.map(|n| n as u32);
        let to_world = Matrix4::translation(self.lo + Vector3::new(0.5, 0.5, 0.5) * self.cell)
            .multiply(&Matrix4::scale(Vector3::new(
                self.cell, self.cell, self.cell,
            )));
        let grid = |name: &str, values: &[f32], background: f32| {
            VdbGrid::from_dense(name, dims, values, [0; 3], to_world, background)
                .with_class("fog volume")
        };
        let ambient = self.options.ambient;
        let heat: Vec<f32> = self.heat.of.iter().map(|h| h + ambient).collect();
        let mut speed = Vec::with_capacity(self.soot.of.len());
        for k in 0..self.n[2] {
            for j in 0..self.n[1] {
                for i in 0..self.n[0] {
                    let p = [i as f32, j as f32, k as f32];
                    // Each way's speed is kept on the walls across it; the
                    // middle of the cell is half a cell along that way.
                    speed.push([0, 1, 2].map(|a| {
                        let mut q = p;
                        q[a] += 0.5;
                        self.speed[a].at(q)
                    }));
                }
            }
        }
        let vel = VdbVectorGrid::from_dense("vel", dims, &speed, [0; 3], to_world, [0.0; 3])
            .with_metadata("vector_type", "contravariant relative");
        VdbFile {
            grids: vec![
                grid("density", &self.soot.of, 0.0),
                grid("temperature", &heat, ambient),
                grid("fuel", &self.fuel.of, 0.0),
            ],
            vector_grids: vec![vel],
            skipped: Vec::new(),
        }
    }
}

// The pressure, by conjugate gradients with a multigrid cycle to precondition
// them (McAdams, Sifakis and Teran).

/// The cells at one size.
#[derive(Debug, Clone)]
pub(crate) struct Level {
    n: [usize; 3],
    /// How many of each one's six walls are not solid; 0 for a solid cell.
    walls: Vec<f32>,
}

/// What a cell is to the pressure of a liquid ([`Level::liquid`]).
pub(crate) const AIR: u8 = 0;
pub(crate) const LIQUID: u8 = 1;
pub(crate) const SOLID: u8 = 2;

impl Level {
    /// The levels for a liquid in a closed box: pressure is solved for in
    /// the [`LIQUID`] cells, is 0 in [`AIR`], and pushes on nothing
    /// [`SOLID`] or outside the box.
    pub(crate) fn liquid(n: [usize; 3], kinds: &[u8]) -> Vec<Level> {
        let mut out = vec![Level::of_kinds(n, kinds)];
        let (mut n, mut kinds) = (n, kinds.to_vec());
        while n.iter().all(|&n| n >= 4) && out.len() < 8 {
            let m = n.map(|n| n.div_ceil(2));
            // A coarse cell is air if any of its eight is, solid if all are.
            let mut air = vec![false; m[0] * m[1] * m[2]];
            let mut solid = vec![true; m[0] * m[1] * m[2]];
            for (i, k) in kinds.iter().enumerate() {
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])].map(|c| c / 2);
                let to = (c[2] * m[1] + c[1]) * m[0] + c[0];
                air[to] |= *k == AIR;
                solid[to] &= *k == SOLID;
            }
            let next: Vec<u8> = (0..air.len())
                .map(|i| {
                    if solid[i] {
                        SOLID
                    } else if air[i] {
                        AIR
                    } else {
                        LIQUID
                    }
                })
                .collect();
            if !next.contains(&LIQUID) {
                break;
            }
            (n, kinds) = (m, next);
            out.push(Level::of_kinds(n, &kinds));
        }
        out
    }

    fn of_kinds(n: [usize; 3], kinds: &[u8]) -> Level {
        let id = |c: [usize; 3]| (c[2] * n[1] + c[1]) * n[0] + c[0];
        let walls = (0..kinds.len())
            .map(|i| {
                if kinds[i] != LIQUID {
                    return 0.0;
                }
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                let mut open = 0.0;
                for a in 0..3 {
                    let (mut l, mut r) = (c, c);
                    l[a] = l[a].wrapping_sub(1);
                    r[a] += 1;
                    open += f32::from(c[a] > 0 && kinds[id(l)] != SOLID);
                    open += f32::from(r[a] < n[a] && kinds[id(r)] != SOLID);
                }
                open
            })
            .collect();
        Level { n, walls }
    }

    fn all(n: [usize; 3], solid: &[bool], floor: bool) -> Vec<Level> {
        let mut out = vec![Level::new(n, solid, floor)];
        let (mut n, mut solid) = (n, solid.to_vec());
        while n.iter().all(|&n| n >= 4) && out.len() < 8 {
            let m = n.map(|n| n.div_ceil(2));
            let mut next = vec![true; m[0] * m[1] * m[2]];
            for (i, s) in solid.iter().enumerate() {
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])].map(|c| c / 2);
                next[(c[2] * m[1] + c[1]) * m[0] + c[0]] &= s;
            }
            (n, solid) = (m, next);
            out.push(Level::new(n, &solid, floor));
        }
        out
    }

    fn new(n: [usize; 3], solid: &[bool], floor: bool) -> Level {
        let id = |c: [usize; 3]| (c[2] * n[1] + c[1]) * n[0] + c[0];
        let walls = (0..solid.len())
            .map(|i| {
                if solid[i] {
                    return 0.0;
                }
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                let mut open = 0.0;
                for a in 0..3 {
                    let (mut l, mut r) = (c, c);
                    l[a] = l[a].wrapping_sub(1);
                    r[a] += 1;
                    let shut = if c[a] == 0 {
                        a == 1 && floor
                    } else {
                        solid[id(l)]
                    };
                    open += f32::from(!shut);
                    open += f32::from(r[a] == n[a] || !solid[id(r)]);
                }
                open
            })
            .collect();
        Level { n, walls }
    }

    /// What the cells round one have, less its own share.
    fn round(&self, x: &[f32], i: usize) -> f32 {
        let [w, h, d] = self.n;
        let (a, b, c) = (i % w, i / w % h, i / (w * h));
        let mut s = 0.0;
        // A solid one has 0.
        if a > 0 {
            s += x[i - 1];
        }
        if a + 1 < w {
            s += x[i + 1];
        }
        if b > 0 {
            s += x[i - w];
        }
        if b + 1 < h {
            s += x[i + w];
        }
        if c > 0 {
            s += x[i - w * h];
        }
        if c + 1 < d {
            s += x[i + w * h];
        }
        s
    }

    fn each(&self, out: &mut [f32], f: impl Fn(usize) -> f32 + Sync + Send) {
        let layer = self.n[0] * self.n[1];
        par_fill_chunks(out, layer, |k, part| {
            for (i, v) in part.iter_mut().enumerate() {
                let i = k * layer + i;
                *v = if self.walls[i] > 0.0 { f(i) } else { 0.0 };
            }
        });
    }

    fn smooth(&self, b: &[f32], x: &mut Vec<f32>, times: usize) {
        let mut y = vec![0.0; x.len()];
        for _ in 0..times {
            self.each(&mut y, |i| {
                let new = (b[i] + self.round(x, i)) / self.walls[i];
                x[i] + 0.8 * (new - x[i])
            });
            std::mem::swap(x, &mut y);
        }
    }
}

/// About what the pressure is for `b`, by way of the coarser levels.
fn cycle(levels: &[Level], b: &[f32]) -> Vec<f32> {
    let l = &levels[0];
    let mut x = vec![0.0; b.len()];
    let Some(next) = levels.get(1) else {
        l.smooth(b, &mut x, 40);
        return x;
    };
    l.smooth(b, &mut x, 2);
    let mut left = vec![0.0; b.len()];
    l.each(&mut left, |i| b[i] - (l.walls[i] * x[i] - l.round(&x, i)));
    let (n, m) = (l.n, next.n);
    let up = |i: usize| {
        let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])].map(|c| c / 2);
        (c[2] * m[1] + c[1]) * m[0] + c[0]
    };
    let mut less = vec![0.0; next.walls.len()];
    for (i, v) in left.iter().enumerate() {
        less[up(i)] += 0.5 * v;
    }
    let fix = cycle(&levels[1..], &less);
    let y = x.clone();
    l.each(&mut x, |i| y[i] + fix[up(i)]);
    l.smooth(b, &mut x, 2);
    x
}

pub(crate) fn solve(levels: &[Level], b: &[f32], x: &mut [f32]) {
    let l = &levels[0];
    let layer = l.n[0] * l.n[1];
    let dot = |a: &[f32], b: &[f32]| -> f64 {
        par_map_range_coarse(l.n[2], |k| {
            let r = k * layer..(k + 1) * layer;
            let of = a[r.clone()].iter().zip(&b[r]);
            of.map(|(a, b)| f64::from(*a) * f64::from(*b)).sum::<f64>()
        })
        .into_iter()
        .sum()
    };
    let size = dot(b, b).sqrt();
    if size == 0.0 {
        x.fill(0.0);
        return;
    }
    let mut r = vec![0.0; b.len()];
    l.each(&mut r, |i| b[i] - (l.walls[i] * x[i] - l.round(x, i)));
    let mut z = cycle(levels, &r);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let mut q = vec![0.0; b.len()];
    for _ in 0..60 {
        if dot(&r, &r).sqrt() <= 1e-4 * size {
            break;
        }
        l.each(&mut q, |i| l.walls[i] * p[i] - l.round(&p, i));
        let pq = dot(&p, &q);
        if !(pq > 0.0) {
            break;
        }
        let a = (rz / pq) as f32;
        for i in 0..x.len() {
            x[i] += a * p[i];
            r[i] -= a * q[i];
        }
        z = cycle(levels, &r);
        let new = dot(&r, &z);
        let b = (new / rz) as f32;
        rz = new;
        for i in 0..p.len() {
            p[i] = z[i] + b * p[i];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::new(x, y, z)
    }

    fn room(options: FireOptions) -> Fire {
        Fire::new(v(-1.0, 0.0, -1.0), v(1.0, 3.0, 1.0), 0.1, options)
    }

    /// A fire's file holds its soot, heat and motion where they are.
    #[test]
    fn a_fire_goes_to_a_vdb_file() {
        let mut fire = Fire::new(
            v(-0.5, 0.0, -0.5),
            v(0.5, 1.5, 0.5),
            0.1,
            FireOptions::default(),
        );
        let burner = |p: Vector3| (p - v(0.0, 0.2, 0.0)).length() - 0.15;
        for _ in 0..12 {
            fire.feed(&burner, &Feed::flame(4.0), 1.0 / 30.0);
            fire.step(1.0 / 30.0);
        }
        let back = VdbFile::parse(&fire.vdb().write().unwrap()).unwrap();
        let n = fire.cells();
        let hi = [n[0] as i32 - 1, n[1] as i32 - 1, n[2] as i32 - 1];
        let soot = back.grid("density").unwrap().dense([0; 3], hi).unwrap();
        assert_eq!(soot, fire.soot());
        assert!(soot.max() > 0.0);
        let heat = back.grid("temperature").unwrap();
        assert_eq!(heat.background, fire.options.ambient);
        assert_eq!(heat.dense([0; 3], hi).unwrap(), fire.temperature());
        // Not every cell is hot, and only those are kept.
        assert!(heat.active_voxels() > 0 && heat.active_voxels() < (n[0] * n[1] * n[2]) as u64);
        // Voxel (i, j, k) is the middle of that cell, and moves as the gas
        // does there.
        let vel = back.vector_grid("vel").unwrap();
        let (_, speeds) = vel.dense_values([0; 3], hi).unwrap();
        let mut moving = 0;
        for (at, s) in speeds.iter().enumerate() {
            let (i, j, k) = (at % n[0], at / n[0] % n[1], at / (n[0] * n[1]));
            let index = Vector3::new(i as f32, j as f32, k as f32);
            let world = index.apply_matrix4(&vel.index_to_world);
            let want = fire.velocity(world);
            assert!(
                (Vector3::new(s[0], s[1], s[2]) - want).length() < 1e-5,
                "{s:?} vs {want:?}"
            );
            moving += usize::from(want.length() > 0.01);
        }
        assert!(moving > 10);
    }

    /// How much more goes out of each cell than came to be there, at most.
    fn off(f: &Fire) -> f32 {
        let mut most = 0.0f32;
        for k in 0..f.n[2] {
            for j in 0..f.n[1] {
                for i in 0..f.n[0] {
                    if f.solid[f.fuel.id(i, j, k)] {
                        continue;
                    }
                    let mut out = 0.0;
                    for a in 0..3 {
                        let mut d = [i, j, k];
                        d[a] += 1;
                        let g = &f.speed[a];
                        out += g.of[g.id(d[0], d[1], d[2])] - g.of[g.id(i, j, k)];
                    }
                    most = most.max((out - f.swell.of[f.swell.id(i, j, k)] * f.cell).abs());
                }
            }
        }
        most
    }

    /// The height of the middle of some values.
    fn height(g: &VoxelGrid) -> f32 {
        let w = (g.dims[0], g.dims[1]);
        let mut sum = (0.0, 0.0);
        for (i, v) in g.values.iter().enumerate() {
            sum.0 += v * (i as u32 / w.0 % w.1) as f32;
            sum.1 += v;
        }
        sum.0 / sum.1
    }

    #[test]
    fn fuel_burns_only_where_it_is_hot() {
        let mut f = room(FireOptions::default());
        let ball = |p: Vector3| (p - Vector3::new(0.0, 0.6, 0.0)).length() - 0.4;
        let cold = Feed {
            fuel: 1.0,
            ..Feed::default()
        };
        f.feed(&ball, &cold, 1.0);
        let was = f.fuel_left();
        f.step(0.1);
        assert!((f.fuel_left() - was).abs() < 0.02 * was);
        assert!(f.hottest() < 300.0);
        // A spark in the middle, and it spreads.
        let spark = |p: Vector3| ball(p) + 0.25;
        f.feed(
            &spark,
            &Feed {
                temperature: 1000.0,
                ..Feed::default()
            },
            1.0,
        );
        for _ in 0..30 {
            f.step(1.0 / 30.0);
        }
        assert!(f.fuel_left() < 0.5 * was, "{} {was}", f.fuel_left());
        assert!(f.soot().max() > 0.05);
    }

    #[test]
    fn hot_smoke_rises_and_cold_smoke_sinks() {
        let ball = |p: Vector3| (p - Vector3::new(0.0, 1.5, 0.0)).length() - 0.3;
        for (hot, up) in [(900.0, true), (0.0, false)] {
            let mut f = room(FireOptions::default());
            f.feed(&ball, &Feed::smoke(1.0, hot), 1.0);
            let was = height(&f.soot());
            for _ in 0..10 {
                f.step(1.0 / 30.0);
            }
            let now = height(&f.soot());
            assert_eq!(now > was, up, "{was} {now}");
            // As much on the left as on the right.
            let s = f.soot();
            let side: f32 = (s.values.iter().enumerate())
                .map(|(i, v)| v * ((i % 20) as f32 - 9.5))
                .sum();
            assert!(side.abs() < 0.01 * s.values.iter().sum::<f32>(), "{side}");
        }
    }

    #[test]
    fn gas_is_neither_lost_nor_made_but_by_burning() {
        let mut f = room(FireOptions::explosion());
        f.block(&|p| (p - Vector3::new(0.5, 1.0, 0.0)).length() - 0.3);
        let ball = |p: Vector3| (p - Vector3::new(0.0, 0.8, 0.0)).length() - 0.3;
        f.feed(&ball, &Feed::flame(1.0), 1.0);
        let dt = 0.01;
        f.burn(dt);
        f.push(dt);
        f.project(dt);
        let made: f32 = f.swell.of.iter().sum::<f32>() * f.cell;
        assert!(made > 1.0);
        assert!(off(&f) < 5e-3 * made, "{} {made}", off(&f));
        // All that burning made has gone out through the sides.
        let mut out = 0.0;
        for a in 0..3 {
            let g = &f.speed[a];
            for (x, s) in g.of.iter().enumerate() {
                let c = [x % g.n[0], x / g.n[0] % g.n[1], x / (g.n[0] * g.n[1])][a];
                if c == 0 {
                    out -= s;
                } else if c == g.n[a] - 1 {
                    out += s;
                }
            }
        }
        assert!((out - made).abs() < 0.01 * made, "{out} {made}");
        // And away from the middle on all sides of it.
        for d in [v(0.0, 0.5, 0.0), v(-0.5, 0.0, 0.0), v(0.0, 0.0, 0.5)] {
            let at = f.velocity(v(0.0, 0.8, 0.0) + d);
            assert!(at.dot(d) > 0.05, "{d:?} {at:?}");
        }
        for _ in 0..10 {
            f.step(1.0 / 30.0);
        }
        assert!(f.solid.iter().zip(&f.soot.of).all(|(s, v)| !s || *v == 0.0));
        assert!(f.heat.of.iter().all(|h| h.is_finite() && *h <= 2200.0));
    }

    #[test]
    fn wind_blows_it_aside() {
        let mut f = room(FireOptions {
            wind: v(2.0, 0.0, 0.0),
            ..FireOptions::default()
        });
        let burner = |p: Vector3| p.length() - 0.3;
        for _ in 0..20 {
            f.feed(&burner, &Feed::flame(3.0), 1.0 / 30.0);
            f.step(1.0 / 30.0);
        }
        let s = f.soot();
        let side: f32 = (s.values.iter().enumerate())
            .map(|(i, v)| v * ((i % 20) as f32 - 9.5))
            .sum();
        assert!(side > 0.5 * s.values.iter().sum::<f32>(), "{side}");
        assert!(f.volume(5.0).emits());
    }
}
