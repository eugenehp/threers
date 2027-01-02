//! Paths for a milling machine, from a solid.
//!
//! The tool stands upright and comes from above, as on a machine with three
//! axes: what is under an overhang is left alone. A path is never lower than
//! the solid lets the tool be, to within the tolerance.
//!
//! [`Milling::adaptive`] roughs with the cut kept as wide as asked,
//! [`Milling::thread`] mills threads into holes, and
//! [`Milling::parallel_leaning`] finishes with a ball that leans over the
//! slope, for [`write_gcode_leaning`].
//!
//! [`Milling::keep_clear`] keeps paths off clamps. Whether the shank and the
//! holder above the cutter are clear too is for [`Block::run`] to say, which
//! mills the paths out of a block of metal.

mod adaptive;
mod lean;
mod threads;

pub use lean::{write_gcode_leaning, LeanPath};

use super::block::Block;
use super::build::Frame;
use super::holes::bores;
use super::CadError;
use crate::brep::Body;
use crate::exporters::GcodePath;
use crate::geometries::finger_box::{offset_round, subtract, PlanarRegion};
use crate::nurbs::{v3, V3};
use std::f64::consts::PI;

type V2 = [f64; 2];
type Tri = [V3; 3];

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// The end of a tool that cuts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cutter {
    pub diameter: f64,
    /// How its edge is rounded: 0 for an end mill, half the diameter for a
    /// ball.
    pub corner: f64,
}

impl Cutter {
    pub fn flat(diameter: f64) -> Cutter {
        Cutter {
            diameter,
            corner: 0.0,
        }
    }

    pub fn ball(diameter: f64) -> Cutter {
        Cutter {
            diameter,
            corner: 0.5 * diameter,
        }
    }

    pub(super) fn radius(&self) -> f64 {
        0.5 * self.diameter
    }

    pub(super) fn check(&self) -> Result<(), CadError> {
        let sound = self.diameter > 0.0 && self.diameter.is_finite();
        if !sound || !(0.0..=self.radius() * (1.0 + 1e-9)).contains(&self.corner) {
            return fail("a cutter needs a diameter, and a corner of no more than half of it");
        }
        Ok(())
    }

    /// How much higher its underside is so far from its middle.
    pub(super) fn rise(&self, q: f64) -> f64 {
        let r = self.corner.min(self.radius());
        let over = (q - (self.radius() - r)).clamp(0.0, r);
        r - (r * r - over * over).max(0.0).sqrt()
    }

    /// How low its tip can go over a triangle, or `so_far` if that is higher.
    fn over(&self, at: V2, t: &Tri, so_far: Option<f64>) -> Option<f64> {
        let big = self.radius();
        let r = self.corner.min(big);
        let best = std::cell::Cell::new(so_far);
        let take = |z: f64| best.set(Some(best.get().map_or(z, |b: f64| b.max(z))));
        // On its face.
        let n = v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
        if let Some(mut n) = v3::normalize(n)
            && n[2].abs() > 1e-9
        {
            if n[2] < 0.0 {
                n = v3::scale(n, -1.0);
            }
            let flat = n[0].hypot(n[1]);
            let way = if flat > 1e-12 {
                [n[0] / flat, n[1] / flat]
            } else {
                [0.0, 0.0]
            };
            let off = (big - r) + r * flat;
            let off = if flat > 1e-12 { off } else { 0.0 };
            let p = [at[0] - way[0] * off, at[1] - way[1] * off];
            if inside(p, t) {
                let d = v3::dot(n, t[0]);
                let z = (d - n[0] * p[0] - n[1] * p[1]) / n[2];
                take(z + r * n[2] - r);
            }
        }
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            // Of its edge, what is under the tool.
            let d = [b[0] - a[0], b[1] - a[1]];
            let f = [a[0] - at[0], a[1] - at[1]];
            let l2 = d[0] * d[0] + d[1] * d[1];
            let (mut near, mut foot) = (0.0, 0.0);
            let (lo, hi) = if l2 < 1e-24 {
                if f[0].hypot(f[1]) > big {
                    continue;
                }
                (0.0, 1.0)
            } else {
                let m = -(f[0] * d[0] + f[1] * d[1]) / l2;
                let c = f[0] * f[0] + f[1] * f[1] - m * m * l2;
                let w = big * big - c;
                if w < 0.0 {
                    continue;
                }
                near = c.max(0.0).sqrt();
                foot = m;
                let w = (w / l2).sqrt();
                let (lo, hi) = ((m - w).max(0.0), (m + w).min(1.0));
                if lo > hi {
                    continue;
                }
                (lo, hi)
            };
            let z = |s: f64| {
                let p = [f[0] + d[0] * s, f[1] + d[1] * s];
                a[2] + (b[2] - a[2]) * s - self.rise(p[0].hypot(p[1]))
            };
            // As high as it could be, which mostly is not enough.
            let top = [lo, hi].map(|s| a[2] + (b[2] - a[2]) * s);
            if best
                .get()
                .is_some_and(|b| top[0].max(top[1]) - self.rise(near) <= b)
            {
                continue;
            }
            take(z(lo));
            take(z(hi));
            if r >= big * (1.0 - 1e-9) && l2 > 1e-24 {
                // A ball on a line, as its circle in the plane through it.
                let l = l2.sqrt();
                let k = (b[2] - a[2]) / l;
                let own = (r * r - near * near).max(0.0).sqrt();
                let s = foot + own * k / (1.0 + k * k).sqrt() / l;
                if s > lo && s < hi {
                    take(z(s));
                }
            } else if r > 0.0 && l2 > 1e-24 {
                // It rises to one place and falls from there, under the lines
                // that it leaves its ends by.
                let e = 1e-4 * (hi - lo);
                let (za, zb) = (z(lo), z(hi));
                let (sa, sb) = ((z(lo + e) - za) / e, (z(hi - e) - zb) / e);
                let meet = (zb - za + sb * (hi - lo)) / (sa + sb).max(1e-300);
                let most = (za + sa * meet.clamp(0.0, hi - lo)).max(za).max(zb);
                let slack = 1e-3 * (hi - lo) * (sa.abs() + sb.abs());
                if best.get().is_some_and(|b| most + slack <= b) {
                    continue;
                }
                let (mut lo, mut hi) = (lo, hi);
                let g = 0.5 * (5f64.sqrt() - 1.0);
                let (mut p, mut q) = (hi - g * (hi - lo), lo + g * (hi - lo));
                let (mut zp, mut zq) = (z(p), z(q));
                for _ in 0..40 {
                    if zp > zq {
                        (hi, q, zq) = (q, p, zp);
                        p = hi - g * (hi - lo);
                        zp = z(p);
                    } else {
                        (lo, p, zp) = (p, q, zq);
                        q = lo + g * (hi - lo);
                        zq = z(q);
                    }
                }
                take(zp.max(zq));
            }
        }
        best.get()
    }
}

/// From above, its edges with it.
fn inside(p: V2, t: &Tri) -> bool {
    let side = |a: &V3, b: &V3| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let s = [side(&t[0], &t[1]), side(&t[1], &t[2]), side(&t[2], &t[0])];
    s.iter().all(|s| *s >= 0.0) || s.iter().all(|s| *s <= 0.0)
}

/// How [`Milling::rough`] takes the bulk off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Roughing {
    /// How deep each level is.
    pub down: f64,
    /// From one round to the next, no more than half the cutter.
    pub over: f64,
    /// What is left on the solid to be finished.
    pub left: f64,
    /// How steeply the tool goes into the metal along its path, in radians.
    pub ramp: f64,
    /// The block there is, by its lowest and highest corner in the setup's
    /// coordinates; the solid's own box if `None`.
    pub stock: Option<[V3; 2]>,
}

impl Roughing {
    pub fn new(down: f64, over: f64) -> Roughing {
        Roughing {
            down,
            over,
            left: 0.0,
            ramp: 0.05,
            stock: None,
        }
    }
}

/// A solid on a machine.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{Cutter, Frame, Milling, Roughing};
/// use threers::exporters::{write_gcode, GcodeOptions};
///
/// // A ball, its top at z = 0 as the machine has it.
/// let ball = Body::sphere([0.0; 3], 20.0);
/// let setup = Frame::XY.offset(20.0);
/// let mill = Milling::new(&ball, &setup, 0.01)?;
/// let rough = Roughing { left: 0.3, ..Roughing::new(4.0, 4.0) };
/// let mut paths = mill.rough(&Cutter::flat(10.0), &rough)?;
/// paths.extend(mill.parallel(&Cutter::ball(6.0), 1.0, 0.0)?);
/// let text = write_gcode(&paths, &GcodeOptions::default());
/// assert!(text.contains("G1"));
/// # Ok::<(), threers::cad::CadError>(())
/// ```
pub struct Milling {
    tris: Vec<Tri>,
    /// Heights of its level faces that look up.
    flats: Vec<f64>,
    lo: V3,
    hi: V3,
    tolerance: f64,
    /// Which triangles are over each square of a grid.
    cells: Vec<Vec<u32>>,
    /// The highest point of those.
    tops: Vec<f64>,
    cell: f64,
    count: [usize; 2],
    holes: Vec<(V3, f64, f64, bool)>,
    clamps: Vec<[V3; 2]>,
}

impl Milling {
    /// A solid as it stands on the machine: `setup` is the machine's zero in
    /// the solid's coordinates, its x and y along the table and its normal
    /// up. Every path is in the setup's coordinates.
    pub fn new(body: &Body, setup: &Frame, tolerance: f64) -> Result<Milling, CadError> {
        if !(tolerance > 0.0 && tolerance.is_finite()) {
            return fail("the tolerance is not above 0");
        }
        let up = setup.normal();
        let on = |p: V3| {
            let d = v3::sub(p, setup.origin);
            [v3::dot(d, setup.x), v3::dot(d, setup.y), v3::dot(d, up)]
        };
        let tris: Vec<Tri> = body
            .solid_triangles(0.5 * tolerance)
            .into_iter()
            .map(|t| t.map(on))
            .collect();
        if tris.is_empty() {
            return fail("there is no solid to mill");
        }
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for p in tris.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let mut flats: Vec<f64> = Vec::new();
        for t in &tris {
            let n = v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
            if n[2] > 0.0 && n[2] >= (1.0 - 1e-9) * v3::norm(n) {
                flats.push(t[0][2]);
            }
        }
        flats.sort_by(f64::total_cmp);
        flats.dedup_by(|a, b| (*a - *b).abs() < tolerance);
        let wide = (hi[0] - lo[0]).max(hi[1] - lo[1]);
        let cell = wide / (tris.len() as f64).sqrt().clamp(1.0, 400.0);
        let count = [0, 1].map(|k| ((hi[k] - lo[k]) / cell).ceil().max(1.0) as usize);
        let mut cells = vec![Vec::new(); count[0] * count[1]];
        let mut tops = vec![f64::MIN; cells.len()];
        let at = |v: f64, k: usize| (((v - lo[k]) / cell).max(0.0) as usize).min(count[k] - 1);
        for (i, t) in tris.iter().enumerate() {
            let span = |k: usize| {
                let v = t.map(|p| p[k]);
                let v = v
                    .iter()
                    .fold((f64::MAX, f64::MIN), |r, v| (r.0.min(*v), r.1.max(*v)));
                at(v.0, k)..=at(v.1, k)
            };
            for y in span(1) {
                for x in span(0) {
                    let c = y * count[0] + x;
                    cells[c].push(i as u32);
                    tops[c] = t.iter().map(|p| p[2]).fold(tops[c], f64::max);
                }
            }
        }
        let holes = bores(body, tolerance).into_iter().filter_map(|h| {
            // Through ones from either side.
            let way = v3::dot(h.axis, up);
            let deep: f64 = h.steps.iter().map(|s| s.depth()).sum();
            let other = v3::sub(h.at, v3::scale(h.axis, deep));
            let at = if way < 0.0 { other } else { h.at };
            let depth = if h.through { deep } else { h.depth };
            (way.abs() > 1.0 - 1e-9 && (way > 0.0 || h.through))
                .then(|| (on(at), h.diameter, depth, h.through))
        });
        Ok(Milling {
            holes: holes.collect(),
            clamps: Vec::new(),
            tris,
            flats,
            lo,
            hi,
            tolerance,
            cells,
            tops,
            cell,
            count,
        })
    }

    /// Keeps every path off boxes: clamps, a vice, bolts. Each is by its lowest
    /// and highest corner in the setup's coordinates. What they cover is not
    /// milled, and a hole under one is not drilled.
    ///
    /// The tool's shank and holder are wider than what cuts: see
    /// [`Block::run`] for whether those are clear too.
    pub fn keep_clear(&mut self, boxes: &[[V3; 2]]) -> Result<(), CadError> {
        for [lo, hi] in boxes {
            if (0..3).any(|k| !(lo[k] < hi[k] && lo[k].is_finite() && hi[k].is_finite())) {
                return fail("a clamp is a box with a size");
            }
        }
        self.clamps = boxes.to_vec();
        Ok(())
    }

    /// What of a path a cutter can go without touching a clamp.
    fn past_clamps(&self, path: Vec<V3>, cutter: &Cutter) -> Vec<GcodePath> {
        let mut runs = vec![path];
        for [lo, hi] in &self.clamps {
            let r = cutter.radius() + self.tolerance;
            // A tool comes from above, so all that is under the top is taken.
            let lo = [lo[0] - r, lo[1] - r, f64::MIN];
            let hi = [hi[0] + r, hi[1] + r, hi[2] + self.tolerance];
            runs = runs.into_iter().flat_map(|p| outside(&p, lo, hi)).collect();
        }
        runs.into_iter().map(GcodePath::new).collect()
    }

    /// The box round it, in the setup's coordinates.
    pub fn bounds(&self) -> [V3; 2] {
        [self.lo, self.hi]
    }

    /// How low the tip of a cutter can go at a place; `None` where it is clear
    /// of the solid.
    pub fn lowest(&self, cutter: &Cutter, at: V2) -> Option<f64> {
        let r = cutter.radius();
        if (0..2).any(|k| at[k] + r < self.lo[k] || at[k] - r > self.hi[k]) {
            return None;
        }
        let span = |k: usize| {
            let on = |v: f64| {
                let v = ((v - self.lo[k]) / self.cell).max(0.0) as usize;
                v.min(self.count[k] - 1)
            };
            on(at[k] - r)..=on(at[k] + r)
        };
        // Squares by how high they could hold the tool, the highest first.
        let mut order: Vec<(f64, usize)> = Vec::new();
        for y in span(1) {
            for x in span(0) {
                let i = y * self.count[0] + x;
                let Some(&top) = self.tops.get(i).filter(|_| !self.cells[i].is_empty()) else {
                    continue;
                };
                let off = [(x, 0), (y, 1)].map(|(i, k)| {
                    let lo = self.lo[k] + i as f64 * self.cell;
                    (lo - at[k]).max(at[k] - lo - self.cell).max(0.0)
                });
                let off = off[0].hypot(off[1]);
                if off <= r {
                    order.push((top - cutter.rise(off), i));
                }
            }
        }
        order.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut best: Option<f64> = None;
        for (most, i) in order {
            if best.is_some_and(|b| most <= b) {
                break;
            }
            for &i in &self.cells[i] {
                let t = &self.tris[i as usize];
                // Not if it cannot be higher.
                let off = [0, 1].map(|k| {
                    let v = t.map(|p| p[k]);
                    let lo = v.iter().copied().fold(f64::MAX, f64::min);
                    let hi = v.iter().copied().fold(f64::MIN, f64::max);
                    (lo - at[k]).max(at[k] - hi).max(0.0)
                });
                let off = off[0].hypot(off[1]);
                let top = t[0][2].max(t[1][2]).max(t[2][2]) - cutter.rise(off);
                if off > r || best.is_some_and(|b| top <= b) {
                    continue;
                }
                best = cutter.over(at, t, best);
            }
        }
        best
    }

    /// What of the solid is above a level, seen from above.
    fn shadow(&self, level: f64) -> Vec<PlanarRegion> {
        let mut all = Vec::new();
        for t in &self.tris {
            let n = v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
            if n[2] <= 1e-9 * v3::norm(n) {
                continue;
            }
            // Its part above, anticlockwise as it looks up.
            let mut out: Vec<V2> = Vec::new();
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                if a[2] > level {
                    out.push([a[0], a[1]]);
                }
                if (a[2] > level) != (b[2] > level) {
                    let s = (level - a[2]) / (b[2] - a[2]);
                    out.push([a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]);
                }
            }
            if out.len() > 2 {
                all.push(PlanarRegion {
                    outer: out,
                    holes: Vec::new(),
                });
            }
        }
        // Neighbours lap a little, so that none leaves a slit.
        let lap = 0.05 * self.tolerance;
        offset_round(&all, lap, 0.5 * lap)
    }

    /// Takes the bulk off in levels, each from the middle of what is free
    /// outwards, and the walls last. Level faces are met at their own height.
    ///
    /// The tool goes into the metal along its path at the ramp's slope, never
    /// straight down.
    pub fn rough(&self, cutter: &Cutter, how: &Roughing) -> Result<Vec<GcodePath>, CadError> {
        self.levels(cutter, how, None, false)
    }

    /// As [`rough`](Self::rough), with the width of the cut kept to
    /// [`over`](Roughing::over) all the way: the tool never goes into a slot
    /// of its own width, nor into a corner with more metal round it than on
    /// a straight stretch. That lets it cut the whole of a level's depth at
    /// once, with the length of its flutes.
    ///
    /// Where metal is shut in on all sides the tool goes down a helix, and
    /// works outwards from there. Each level ends with a round along its
    /// walls. A slot too narrow for a helix is cut as `rough` cuts it.
    ///
    /// The width is kept on a grid of squares a tenth of the tool's radius
    /// wide: it is near what is asked for, not exactly it.
    pub fn adaptive(&self, cutter: &Cutter, how: &Roughing) -> Result<Vec<GcodePath>, CadError> {
        self.levels(cutter, how, None, true)
    }

    /// As [`rough`](Self::rough), but only where `stock` still has metal: what
    /// a larger cutter could not get to.
    pub fn rest(
        &self,
        cutter: &Cutter,
        how: &Roughing,
        stock: &Block,
    ) -> Result<Vec<GcodePath>, CadError> {
        self.levels(cutter, how, Some(stock), false)
    }

    fn levels(
        &self,
        cutter: &Cutter,
        how: &Roughing,
        rest: Option<&Block>,
        adaptive: bool,
    ) -> Result<Vec<GcodePath>, CadError> {
        cutter.check()?;
        let r = cutter.radius();
        let [lo, hi] = how.stock.unwrap_or([self.lo, self.hi]);
        if !(how.down > self.tolerance && how.down.is_finite()) {
            return fail("roughing needs a depth for each level");
        }
        if !(how.over > self.tolerance && how.over <= r * (1.0 + 1e-9)) {
            return fail("a round is no further from the last than half the cutter");
        }
        if !(how.left >= 0.0 && how.left.is_finite()) {
            return fail("what is left to finish is not below 0");
        }
        if !(how.ramp > 1e-3 && how.ramp < 1.0) {
            return fail("a ramp is between 0.001 and 1 radian");
        }
        if (0..3).any(|k| !(lo[k] < hi[k] && lo[k].is_finite() && hi[k].is_finite())) {
            return fail("the stock has no size");
        }
        let floor = lo[2].max(self.lo[2]);
        // Its levels, and the level faces'.
        let n = ((hi[2] - floor - how.left) / how.down).ceil().max(0.0) as usize;
        let mut levels: Vec<f64> = (1..=n)
            .map(|i| (hi[2] - how.down * i as f64).max(floor))
            .collect();
        let flats = self.flats.iter().map(|z| z + how.left);
        levels.extend(flats.filter(|z| *z < hi[2] - self.tolerance && *z > floor));
        levels.sort_by(|a, b| b.total_cmp(a));
        levels.dedup_by(|a, b| (*a - *b).abs() < self.tolerance);
        let room = PlanarRegion {
            outer: vec![
                [lo[0] - r, lo[1] - r],
                [hi[0] + r, lo[1] - r],
                [hi[0] + r, hi[1] + r],
                [lo[0] - r, hi[1] + r],
            ],
            holes: Vec::new(),
        };
        let fine = 0.25 * self.tolerance;
        let mut out = Vec::new();
        let mut above = hi[2];
        for z in levels {
            let taken = self.shadow(z - how.left + 0.1 * self.tolerance);
            let mut taken = offset_round(&taken, r + how.left + fine, fine);
            for [lo, hi] in self.clamps.iter().filter(|c| c[1][2] > z) {
                let outer = vec![
                    [lo[0], lo[1]],
                    [hi[0], lo[1]],
                    [hi[0], hi[1]],
                    [lo[0], hi[1]],
                ];
                let all = [PlanarRegion {
                    outer,
                    holes: Vec::new(),
                }];
                taken.extend(offset_round(&all, r + self.tolerance, fine));
            }
            let mut free = subtract(std::slice::from_ref(&room), &taken);
            if let Some(stock) = rest {
                // Near what is still higher than this level will be.
                let over = z + how.left.max(4.0 * self.tolerance);
                let near = stock.above(over, |p| {
                    // The metal that is the part's own stays.
                    let point = Cutter::flat(1e-6);
                    self.lowest(&point, p)
                        .is_none_or(|own| own < z + self.tolerance)
                });
                let near = offset_round(&near, r, 0.1 * r);
                let whole = subtract(std::slice::from_ref(&room), &near);
                free = subtract(&free, &whole);
            }
            if adaptive {
                let stock = [[lo[0], lo[1]], [hi[0], hi[1]]];
                if self.cleared(&free, r, how.over, how.ramp, above, z, stock, &mut out) {
                    above = z;
                    continue;
                }
            }
            // Rounds, the outermost first.
            let mut rounds: Vec<Vec<Vec<V2>>> = Vec::new();
            let mut now = free;
            while !now.is_empty() {
                let rings = now.iter();
                let rings = rings.flat_map(|r| std::iter::once(&r.outer).chain(&r.holes));
                rounds.push(
                    rings
                        .filter(|r| length(r) > self.tolerance)
                        .cloned()
                        .collect(),
                );
                now = offset_round(&now, -how.over, 0.02 * how.over);
            }
            for mut rings in rounds.into_iter().rev() {
                // The nearest next.
                while !rings.is_empty() {
                    let from = out
                        .last()
                        .and_then(|p: &GcodePath| p.points.last().copied());
                    let (i, k) = nearest(&rings, from.unwrap_or(lo));
                    let mut ring = rings.swap_remove(i);
                    ring.rotate_left(k);
                    out.push(ramped(&ring, above, z, how.ramp));
                }
            }
            above = z;
        }
        Ok(out)
    }

    /// Goes round the solid and its pockets at one depth after another: for
    /// walls. An end mill only, whose side is what cuts.
    pub fn contour(&self, cutter: &Cutter, down: f64) -> Result<Vec<GcodePath>, CadError> {
        cutter.check()?;
        if cutter.corner > 0.0 {
            return fail("going round at a depth is for a flat end mill");
        }
        if !(down > self.tolerance && down.is_finite()) {
            return fail("going round needs a depth for each level");
        }
        let (top, floor) = (self.hi[2], self.lo[2]);
        let n = ((top - floor) / down).ceil().max(1.0) as usize;
        let mut levels: Vec<f64> = (1..=n)
            .map(|i| (top - down * i as f64).max(floor))
            .collect();
        levels.extend(
            self.flats
                .iter()
                .filter(|z| **z < top - self.tolerance && **z > floor),
        );
        levels.sort_by(|a, b| b.total_cmp(a));
        levels.dedup_by(|a, b| (*a - *b).abs() < self.tolerance);
        let fine = 0.25 * self.tolerance;
        let mut out = Vec::new();
        for z in levels {
            let taken = self.shadow(z + 0.1 * self.tolerance);
            for r in offset_round(&taken, cutter.radius() + fine, fine) {
                for ring in std::iter::once(&r.outer).chain(&r.holes) {
                    // The metal to its right, so that it is cut downwards.
                    let mut p: Vec<V3> = ring.iter().map(|p| [p[0], p[1], z]).collect();
                    p.reverse();
                    p.push(p[0]);
                    out.extend(self.past_clamps(p, cutter));
                }
            }
        }
        Ok(out)
    }

    /// Goes to and fro over the solid, `over` from one line to the next and
    /// turned by `angle` from x: for slopes and rounded shapes.
    pub fn parallel(
        &self,
        cutter: &Cutter,
        over: f64,
        angle: f64,
    ) -> Result<Vec<GcodePath>, CadError> {
        cutter.check()?;
        if !(over > self.tolerance && over.is_finite() && angle.is_finite()) {
            return fail("going to and fro needs a distance between its lines");
        }
        let (s, c) = angle.sin_cos();
        let r = cutter.radius();
        // The box as the lines have it.
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for k in 0..4 {
            let p = [
                if k & 1 == 0 {
                    self.lo[0] - r
                } else {
                    self.hi[0] + r
                },
                if k & 2 == 0 {
                    self.lo[1] - r
                } else {
                    self.hi[1] + r
                },
            ];
            let q = [p[0] * c + p[1] * s, p[1] * c - p[0] * s];
            for i in 0..2 {
                lo[i] = lo[i].min(q[i]);
                hi[i] = hi[i].max(q[i]);
            }
        }
        let floor = self.lo[2];
        let at = |q: V2| {
            let p = [q[0] * c - q[1] * s, q[0] * s + q[1] * c];
            [
                p[0],
                p[1],
                self.lowest(cutter, p).unwrap_or(floor).max(floor),
            ]
        };
        let n = ((hi[1] - lo[1]) / over).ceil().max(1.0) as usize;
        let mut ends: Vec<V2> = Vec::new();
        for i in 0..=n {
            let y = lo[1] + (hi[1] - lo[1]) * i as f64 / n as f64;
            let row = [[lo[0], y], [hi[0], y]];
            ends.extend(if i % 2 == 0 { row } else { [row[1], row[0]] });
        }
        let mut path: Vec<V3> = vec![at(ends[0])];
        // Looked at so often that nothing wider than that is stepped over.
        let coarse = (0.25 * r).min(over).max(4.0 * self.tolerance);
        for w in ends.windows(2) {
            let long = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
            let n = (long / coarse).ceil().max(1.0) as usize;
            let on = |t: f64| [0, 1].map(|k| w[0][k] + (w[1][k] - w[0][k]) * t);
            let mut run = vec![*path.last().expect("it has a start")];
            let mut from = (0.0, run[0]);
            for i in 1..=n {
                let t = i as f64 / n as f64;
                let to = (t, at(on(t)));
                self.between(&at, &on, from, to, 0, &mut run);
                run.push(to.1);
                from = to;
            }
            path.extend(thinned(&run, 0.25 * self.tolerance).into_iter().skip(1));
        }
        Ok(self.past_clamps(path, cutter))
    }

    /// Points between two where the straight way from one to the other is not
    /// where the tool goes.
    fn between(
        &self,
        at: &dyn Fn(V2) -> V3,
        on: &dyn Fn(f64) -> V2,
        (a, p): (f64, V3),
        (b, q): (f64, V3),
        deep: usize,
        out: &mut Vec<V3>,
    ) {
        if deep > 12 || v3::dist(p, q) < 0.5 * self.tolerance {
            return;
        }
        let m = 0.5 * (a + b);
        let thirds = [1.0 / 3.0, 0.5, 2.0 / 3.0];
        let off = thirds.map(|t| {
            let here = at(on(a + (b - a) * t))[2];
            (here - (p[2] + (q[2] - p[2]) * t)).abs()
        });
        if off.iter().all(|o| *o <= 0.25 * self.tolerance) {
            return;
        }
        let mid = at(on(m));
        self.between(at, on, (a, p), (m, mid), deep + 1, out);
        out.push(mid);
        self.between(at, on, (m, mid), (b, q), deep + 1, out);
    }

    /// Down the middle of each hole of a drill's size that is open from
    /// above: a point each, that
    /// [`write_gcode`](crate::exporters::write_gcode) drills, in steps if it
    /// is told to. Through holes are drilled `past` the far side, which is to
    /// be enough for the drill's point.
    pub fn drill(&self, diameter: f64, past: f64) -> Vec<GcodePath> {
        let r = 0.5 * diameter;
        let held = |p: V3| {
            self.clamps.iter().any(|[lo, hi]| {
                (0..2).all(|k| p[k] + r > lo[k] && p[k] - r < hi[k]) && hi[2] > p[2]
            })
        };
        let fits = |h: &&(V3, f64, f64, bool)| {
            (h.1 - diameter).abs() <= self.tolerance && !held(v3::sub(h.0, [0.0, 0.0, h.2]))
        };
        let points = self
            .holes
            .iter()
            .filter(fits)
            .map(|(p, _, depth, through)| {
                let more = if *through { past.max(0.0) } else { 0.0 };
                [p[0], p[1], p[2] - depth - more]
            });
        let mut left: Vec<V3> = points.collect();
        let mut out = Vec::new();
        let mut from = [self.lo[0], self.lo[1]];
        while !left.is_empty() {
            let far = |p: &V3| (p[0] - from[0]).hypot(p[1] - from[1]);
            let i = (0..left.len())
                .min_by(|&a, &b| far(&left[a]).total_cmp(&far(&left[b])))
                .expect("there is one");
            let p = left.swap_remove(i);
            from = [p[0], p[1]];
            out.push(GcodePath::new(vec![p]));
        }
        out
    }
}

/// The stretches of a line that are not in a box.
fn outside(p: &[V3], lo: V3, hi: V3) -> Vec<Vec<V3>> {
    let mut out = Vec::new();
    let mut run = vec![p[0]];
    for w in p.windows(2) {
        let d = v3::sub(w[1], w[0]);
        let (mut a, mut b) = (0.0f64, 1.0f64);
        for k in 0..3 {
            if d[k].abs() < 1e-12 {
                if w[0][k] <= lo[k] || w[0][k] >= hi[k] {
                    (a, b) = (1.0, 0.0);
                }
                continue;
            }
            let (s, t) = ((lo[k] - w[0][k]) / d[k], (hi[k] - w[0][k]) / d[k]);
            a = a.max(s.min(t));
            b = b.min(s.max(t));
        }
        if a >= b {
            if run.is_empty() {
                run.push(w[0]);
            }
            run.push(w[1]);
            continue;
        }
        let at = |t: f64| v3::add(w[0], v3::scale(d, t));
        if a > 0.0 {
            if run.is_empty() {
                run.push(w[0]);
            }
            run.push(at(a));
        }
        if run.len() > 1 {
            out.push(std::mem::take(&mut run));
        }
        run.clear();
        if b < 1.0 {
            run.extend([at(b), w[1]]);
        }
    }
    if run.len() > 1 {
        out.push(run);
    }
    out
}

fn length(ring: &[V2]) -> f64 {
    let n = ring.len();
    let side = |i: usize| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        (a[0] - b[0]).hypot(a[1] - b[1])
    };
    (0..n).map(side).sum()
}

/// Which ring has the point nearest to a place, and which point that is.
fn nearest(rings: &[Vec<V2>], from: V3) -> (usize, usize) {
    let all = rings.iter().enumerate();
    let all = all.flat_map(|(i, r)| r.iter().enumerate().map(move |(k, p)| (i, k, p)));
    let far = |p: &V2| (p[0] - from[0]).hypot(p[1] - from[1]);
    all.min_by(|a, b| far(a.2).total_cmp(&far(b.2)))
        .map_or((0, 0), |(i, k, _)| (i, k))
}

/// Round a ring from one height down to another, and then once more level.
fn ramped(ring: &[V2], from: f64, to: f64, slope: f64) -> GcodePath {
    let n = ring.len();
    let mut out = vec![[ring[0][0], ring[0][1], from]];
    let (mut z, mut k) = (from, 0);
    let fall = slope.tan();
    while z > to {
        let (a, b) = (ring[k % n], ring[(k + 1) % n]);
        let l = (a[0] - b[0]).hypot(a[1] - b[1]);
        let down = l * fall;
        if z - down <= to {
            let t = if down > 0.0 { (z - to) / down } else { 1.0 };
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, to]);
            z = to;
            if t < 1.0 {
                out.push([b[0], b[1], to]);
            }
        } else {
            z -= down;
            out.push([b[0], b[1], z]);
        }
        k += 1;
    }
    // Once round from where it got down, and to there.
    for i in 0..n {
        let p = ring[(k + 1 + i) % n];
        out.push([p[0], p[1], to]);
    }
    GcodePath::new(out)
}

/// A line without the points that say nothing.
fn thinned(p: &[V3], tolerance: f64) -> Vec<V3> {
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut todo = vec![(0, p.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let d = v3::sub(p[b], p[a]);
        let l2 = v3::dot(d, d).max(1e-300);
        let off = |i: usize| {
            let e = v3::sub(p[i], p[a]);
            let t = (v3::dot(e, d) / l2).clamp(0.0, 1.0);
            v3::norm(v3::sub(e, v3::scale(d, t)))
        };
        let Some(m) = (a + 1..b).max_by(|&i, &j| off(i).total_cmp(&off(j))) else {
            continue;
        };
        if off(m) > tolerance {
            keep[m] = true;
            todo.extend([(a, m), (m, b)]);
        }
    }
    p.iter().zip(&keep).filter(|k| *k.1).map(|k| *k.0).collect()
}

/// How steep a drill's point is: what [`Milling::drill`] is to go past a
/// through hole for a point of `angle` (118° is usual) to be clear.
pub fn drill_point(diameter: f64, angle: f64) -> f64 {
    0.5 * diameter / (0.5 * angle.clamp(0.1, PI)).tan()
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::params::Params;

    /// A block with a pocket, a step and a through hole, its top at 0.
    fn block() -> Body {
        let mut h = History::new(1e-3);
        let mut add = |points: &[V2], f: &dyn Fn(FeatureId) -> Feature| {
            let mut s = Sketch::new();
            s.polygon(points);
            let s = h.add("s", Feature::sketch(s, Frame::XY));
            h.add("f", f(s));
        };
        add(
            &[[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]],
            &|s| Feature::extrude(s, -20.0),
        );
        add(
            &[[8.0, 8.0], [32.0, 8.0], [32.0, 32.0], [8.0, 32.0]],
            &|s| Feature::cut(s, -7.0, 0.0),
        );
        add(
            &[[45.0, -1.0], [61.0, -1.0], [61.0, 41.0], [45.0, 41.0]],
            &|s| Feature::cut(s, -12.0, 0.0),
        );
        let mut s = Sketch::new();
        s.point([52.0, 20.0]);
        let s = h.add("s", Feature::sketch(s, Frame::XY.offset(-12.0)));
        h.add("h", Feature::hole(s, Hole::through(5.0)));
        h.rebuild(&Params::new()).unwrap().body.clone()
    }

    /// What is left of a block once paths have been cut, on a grid.
    fn cut(paths: &[GcodePath], c: &Cutter, lo: V2, hi: V2, top: f64, step: f64) -> Vec<(V2, f64)> {
        let n = [0, 1].map(|k| ((hi[k] - lo[k]) / step) as usize);
        let mut left = vec![top; n[0] * n[1]];
        let at = |x: usize, y: usize| {
            [
                lo[0] + (x as f64 + 0.5) * step,
                lo[1] + (y as f64 + 0.5) * step,
            ]
        };
        let r = c.radius();
        for p in paths {
            for w in p.points.windows(2) {
                let long = v3::dist(w[0], w[1]);
                let m = (long / (0.5 * step)).ceil().max(1.0) as usize;
                for i in 0..=m {
                    let t = i as f64 / m as f64;
                    let q = v3::add(w[0], v3::scale(v3::sub(w[1], w[0]), t));
                    let range = |k: usize| {
                        let a = ((q[k] - r - lo[k]) / step).floor().max(0.0) as usize;
                        let b = ((q[k] + r - lo[k]) / step).ceil().max(0.0) as usize;
                        a.min(n[k])..b.min(n[k])
                    };
                    for y in range(1) {
                        for x in range(0) {
                            let p = at(x, y);
                            let d = (p[0] - q[0]).hypot(p[1] - q[1]);
                            if d <= r {
                                let z = q[2] + c.rise(d);
                                let l = &mut left[y * n[0] + x];
                                *l = l.min(z);
                            }
                        }
                    }
                }
            }
        }
        (0..left.len())
            .map(|i| (at(i % n[0], i / n[0]), left[i]))
            .collect()
    }

    #[test]
    fn a_block_is_roughed_and_its_walls_finished() {
        let mill = Milling::new(&block(), &Frame::XY, 0.01).unwrap();
        let c = Cutter::flat(8.0);
        let how = Roughing {
            left: 0.5,
            stock: Some([[0.0, 0.0, -20.0], [60.0, 40.0, 2.0]]),
            ..Roughing::new(3.0, 4.0)
        };
        let paths = mill.rough(&c, &how).unwrap();
        let point = Cutter::flat(1e-6);
        let left = cut(&paths, &c, [0.0, 0.0], [60.0, 40.0], 2.0, 0.5);
        for (p, z) in &left {
            let own = mill.lowest(&point, *p).unwrap_or(-20.0);
            assert!(*z > own + 0.45, "{p:?} {z} {own}");
            // In the open its level faces are met: in the pocket and on the
            // step, a tool's corner from the walls.
            let pocket = (0..2).all(|k| p[k] > 12.5 && p[k] < 27.5);
            if pocket {
                assert!((z + 6.5).abs() < 0.02, "{p:?} {z}");
            }
            if p[0] > 46.0 && own > -13.0 {
                assert!((z + 11.5).abs() < 0.02, "{p:?} {z}");
            }
        }
        // It never goes straight down into the metal.
        for w in paths.iter().flat_map(|p| p.points.windows(2)) {
            let run = (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]);
            assert!(w[0][2] - w[1][2] <= 0.051 * run + 1e-9);
        }
        // Round the walls, to size.
        let walls = mill.contour(&c, 5.0).unwrap();
        for p in walls.iter().flat_map(|p| &p.points) {
            let low = mill.lowest(&c, [p[0], p[1]]).unwrap_or(-20.0);
            assert!(p[2] > low - 0.01, "{p:?} {low}");
        }
        let left = cut(&walls, &c, [0.0, 0.0], [60.0, 40.0], 0.0, 0.5);
        let near = |p: V2| left.iter().find(|l| l.0 == p).map(|l| l.1).unwrap();
        assert!((near([8.25, 20.25]) + 7.0).abs() < 0.02);
        assert!(near([7.75, 20.25]) == 0.0);
        // Its hole.
        let holes = mill.drill(5.0, drill_point(5.0, 2.06));
        assert_eq!(holes.len(), 1);
        let p = holes[0].points[0];
        assert!(
            (p[0] - 52.0).abs() < 1e-6 && p[2] < -21.4 && p[2] > -21.6,
            "{p:?}"
        );
        assert!(mill.drill(6.0, 1.0).is_empty());
    }

    #[test]
    fn a_dome_is_finished_by_a_ball() {
        let dome = Body::sphere([0.0; 3], 20.0);
        for (c, over) in [
            (Cutter::ball(6.0), 1.0),
            (Cutter::flat(6.0), 1.0),
            (
                Cutter {
                    diameter: 8.0,
                    corner: 2.0,
                },
                1.0,
            ),
        ] {
            let mill = Milling::new(&dome, &Frame::XY.offset(20.0), 0.02).unwrap();
            // Where it touches is known.
            for x in [0.0f64, 3.0, 9.0, 15.0] {
                let (big, r) = (c.radius(), c.corner);
                // The ring its edge turns about rests on a larger dome.
                let q = (x - (big - r)).max(0.0);
                let z = ((20.0 + r) * (20.0 + r) - q * q).sqrt() - r - 20.0;
                let got = mill.lowest(&c, [x * 0.6, x * 0.8]).unwrap();
                assert!((got - z).abs() < 0.02, "{c:?} {x}: {got} {z}");
            }
            let paths = mill.parallel(&c, over, 0.4).unwrap();
            for p in &paths[0].points {
                let low = mill.lowest(&c, [p[0], p[1]]).unwrap_or(-40.0).max(-40.0);
                assert!((p[2] - low).abs() < 1e-9);
            }
            let left = cut(&paths, &c, [-20.0; 2], [20.0; 2], 0.0, 0.25);
            let mut most: f64 = 0.0;
            for (p, z) in left {
                let d = p[0].hypot(p[1]);
                let own = if d < 20.0 {
                    (400.0 - d * d).sqrt() - 20.0
                } else {
                    -40.0
                };
                assert!(d > 19.5 || z > own - 0.05, "{p:?} {z} {own}");
                if d < 12.0 {
                    most = most.max(z - own);
                }
            }
            // Ridges: a ball's are as wide as its lines are apart.
            let most_of_ball = 0.5 * 0.5 / (2.0 * 3.0) * 1.6 + 0.05;
            assert!(c.corner < 3.0 || most < most_of_ball, "{most}");
        }
    }

    #[test]
    fn what_cannot_be_milled_says_so() {
        let mill = Milling::new(&block(), &Frame::XY, 0.01).unwrap();
        let c = Cutter::flat(8.0);
        assert!(mill.rough(&c, &Roughing::new(3.0, 5.0)).is_err());
        assert!(mill.rough(&c, &Roughing::new(0.0, 2.0)).is_err());
        assert!(mill.contour(&Cutter::ball(8.0), 2.0).is_err());
        assert!(mill.parallel(&Cutter::flat(0.0), 1.0, 0.0).is_err());
        // A tool wider than the pocket stays out of it.
        let wide = Cutter::flat(30.0);
        let paths = mill.rough(&wide, &Roughing::new(5.0, 10.0)).unwrap();
        for p in paths.iter().flat_map(|p| &p.points) {
            let low = mill.lowest(&wide, [p[0], p[1]]).unwrap_or(-20.0);
            assert!(p[2] > low - 0.01);
        }
    }
}
