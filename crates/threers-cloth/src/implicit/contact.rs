//! The cloth against itself: vertex–triangle and edge–edge pairs, their
//! contact and friction forces, and the planar truncation of *Divide and
//! Truncate*, which keeps an intersection-free cloth intersection-free.
//!
//! Every pair closer than the query radius when pairs were last gathered is
//! listed. Before a move, each listed pair is divided by the plane halfway
//! between its closest points, square to the line joining them; the two
//! primitives are convex, so each lies wholly on its own side, and as long as
//! no vertex crosses, they cannot meet anywhere along the move. Pairs *not*
//! listed were at least the query radius apart, so they cannot meet while no
//! vertex strays half of it from where pairs were gathered.

use crate::math::Vec3;

/// How much of the way to a dividing plane, or to the query bound, a vertex
/// may go in one move.
pub(crate) const RELAX: f32 = 0.85;

/// How near a dividing plane a move may end, m: half the least gap between
/// two layers. Without it a pair pressed together with nothing to push it
/// apart closes geometrically until its gap is lost in rounding.
const LEAST: f32 = 2e-5;

/// The way to go toward a plane from height `s` above it.
#[inline]
fn room(s: f32) -> f32 {
    (RELAX * s).min(s - LEAST).max(0.0)
}

/// The point of a triangle closest to `p`, as weights of its corners
/// (Ericson, *Real-Time Collision Detection*, 5.1.5).
pub(crate) fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> [f32; 3] {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    if ab.cross(ac).length_squared() < 1e-7 * ab.length_squared() * ac.length_squared() {
        // a needle: its inside is lost in rounding, its edges are not
        return closest_on_outline(p, [a, b, c]);
    }
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let t = d1 / (d1 - d3);
        return [1.0 - t, t, 0.0];
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let t = d2 / (d2 - d6);
        return [1.0 - t, 0.0, t];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let t = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - t, t];
    }
    let s = 1.0 / (va + vb + vc);
    [1.0 - (vb + vc) * s, vb * s, vc * s]
}

fn closest_on_outline(p: Vec3, t: [Vec3; 3]) -> [f32; 3] {
    let mut best = ([1.0, 0.0, 0.0], f32::MAX);
    for k in 0..3 {
        let (a, j) = (t[k], (k + 1) % 3);
        let e = t[j] - a;
        let s = ((p - a).dot(e) / e.length_squared().max(1e-30)).clamp(0.0, 1.0);
        let d = (p - a - e * s).length_squared();
        if d < best.1 {
            let mut w = [0.0; 3];
            w[k] = 1.0 - s;
            w[j] = s;
            best = (w, d);
        }
    }
    best.0
}

/// The closest points of segments `p0 p1` and `q0 q1`, as fractions along
/// each (Ericson, 5.1.9).
pub(crate) fn closest_on_segments(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> (f32, f32) {
    let (d1, d2, r) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, e) = (d1.length_squared(), d2.length_squared());
    let f = d2.dot(r);
    if a <= 1e-18 && e <= 1e-18 {
        return (0.0, 0.0);
    }
    if a <= 1e-18 {
        return (0.0, (f / e).clamp(0.0, 1.0));
    }
    let c = d1.dot(r);
    if e <= 1e-18 {
        return ((-c / a).clamp(0.0, 1.0), 0.0);
    }
    let b = d1.dot(d2);
    let den = a * e - b * b;
    let mut s = if den > 1e-6 * a * e {
        ((b * f - c * e) / den).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut t = (b * s + f) / e;
    if t < 0.0 {
        t = 0.0;
        s = (-c / a).clamp(0.0, 1.0);
    } else if t > 1.0 {
        t = 1.0;
        s = ((b - c) / a).clamp(0.0, 1.0);
    }
    (s, t)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Pair {
    /// A vertex then a triangle's three, or two edges' ends.
    pub v: [u32; 4],
    pub edges: bool,
    /// Contact starts at this distance: the contact radius, or less for
    /// primitives that lie closer than that in the rest shape.
    pub radius: f32,
    /// How far apart they were when pairs were gathered.
    pub apart: f32,
}

/// A pair at some configuration.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gap {
    /// Signed weights of the four vertices: `Σ wᵢ xᵢ` is the vector from the
    /// second primitive to the first.
    pub w: [f32; 4],
    pub distance: f32,
    pub normal: Vec3,
}

impl Pair {
    #[inline]
    pub fn first(&self, k: usize) -> bool {
        k == 0 || (self.edges && k == 1)
    }

    /// The corners at `x`, written out: `map` here stays a call per corner.
    #[inline(always)]
    fn corners(&self, x: &[Vec3]) -> [Vec3; 4] {
        let [a, b, c, d] = self.v;
        [x[a as usize], x[b as usize], x[c as usize], x[d as usize]]
    }

    /// A lower bound on the pair's distance now, given how far each vertex
    /// has moved since pairs were gathered: neither primitive has come closer
    /// than its farthest-moved corner.
    #[inline(always)]
    pub fn at_least(&self, moved: &[f32]) -> f32 {
        let [a, b, c, d] = self.v;
        let (a, b) = (moved[a as usize], moved[b as usize]);
        let cd = moved[c as usize].max(moved[d as usize]);
        let (first, second) = if self.edges {
            (a.max(b), cd)
        } else {
            (a, b.max(cd))
        };
        self.apart - first - second
    }

    #[inline]
    pub fn gap(&self, x: &[Vec3]) -> Gap {
        let p = self.corners(x);
        let w = if self.edges {
            let (s, t) = closest_on_segments(p[0], p[1], p[2], p[3]);
            [1.0 - s, s, t - 1.0, -t]
        } else {
            let b = closest_on_triangle(p[0], p[1], p[2], p[3]);
            [1.0, -b[0], -b[1], -b[2]]
        };
        // from differences, which keep their digits far from the origin
        let o = p[0];
        let d = (p[1] - o) * w[1] + (p[2] - o) * w[2] + (p[3] - o) * w[3];
        let l = d.length();
        Gap {
            w,
            distance: l,
            normal: if l > 1e-12 { d / l } else { Vec3::ZERO },
        }
    }
}

impl Pair {
    /// A direction from the second primitive to the first, and each corner's
    /// room to move toward the plane halfway between them.
    ///
    /// Any direction that separates the two will do. The line joining their
    /// closest points is the widest, but for slivers rounding can turn it, so
    /// the face's normal (or the edges' common one) stands by. If neither
    /// separates them nobody moves: that is a room of −1.
    fn divide(&self, x: &[Vec3]) -> (Vec3, [f32; 4]) {
        let [o, b, c, d] = self.corners(x);
        let p = [Vec3::ZERO, b - o, c - o, d - o];
        let across = |n: Vec3| {
            let r = [0.0, p[1].dot(n), p[2].dot(n), p[3].dot(n)];
            let (hi, lo) = if self.edges {
                (r[0].min(r[1]), r[2].max(r[3]))
            } else {
                (r[0], r[1].max(r[2]).max(r[3]))
            };
            (r, hi, lo)
        };
        let mut n = self.gap(x).normal;
        let (mut r, mut hi, mut lo) = across(n);
        let square = if self.edges {
            p[1].cross(p[3] - p[2])
        } else {
            (p[2] - p[1]).cross(p[3] - p[1])
        }
        .normalize_or_zero();
        for m in [square, -square] {
            let (r2, h2, l2) = across(m);
            if h2 - l2 > hi - lo {
                (n, r, hi, lo) = (m, r2, h2, l2);
            }
        }
        if hi <= lo {
            return (n, [-1.0; 4]);
        }
        let m = 0.5 * (hi + lo);
        let near = |k: usize| room(if self.first(k) { r[k] - m } else { m - r[k] });
        (n, [near(0), near(1), near(2), near(3)])
    }
}

/// The smoothed Coulomb potential's slope: `ψ'(s)` over `s`, so it can be
/// multiplied by the slip itself.
#[inline]
pub(crate) fn slip_slope(s: f32, eps: f32) -> f32 {
    if s < eps {
        2.0 / eps - s / (eps * eps)
    } else {
        1.0 / s
    }
}

/// `f(index, item, out)` over the items, across threads when there are
/// many; `out` ends up in the items' order either way.
fn each<T: Sync>(items: &[T], out: &mut Vec<Pair>, f: impl Fn(usize, &T, &mut Vec<Pair>) + Sync) {
    #[cfg(feature = "parallel")]
    if items.len() > 512 {
        use rayon::prelude::*;
        let parts: Vec<Vec<Pair>> = items
            .par_chunks(128)
            .enumerate()
            .map(|(c, part)| {
                let mut out = Vec::new();
                for (k, t) in part.iter().enumerate() {
                    f(128 * c + k, t, &mut out);
                }
                out
            })
            .collect();
        parts.into_iter().for_each(|p| out.extend(p));
        return;
    }
    for (i, t) in items.iter().enumerate() {
        f(i, t, out);
    }
}

#[derive(Clone, Debug, Default)]
struct Grid {
    start: Vec<u32>,
    entries: Vec<u32>,
    cells: Vec<[i32; 3]>,
}

fn cell_of(p: Vec3, inv: f32) -> [i32; 3] {
    [
        (p.x * inv).floor() as i32,
        (p.y * inv).floor() as i32,
        (p.z * inv).floor() as i32,
    ]
}
fn hash(c: [i32; 3], mask: usize) -> usize {
    let h = c[0].wrapping_mul(73_856_093)
        ^ c[1].wrapping_mul(19_349_663)
        ^ c[2].wrapping_mul(83_492_791);
    h as u32 as usize & mask
}

impl Grid {
    fn build(&mut self, centers: impl Iterator<Item = Vec3>, inv: f32) {
        self.cells.clear();
        self.cells.extend(centers.map(|p| cell_of(p, inv)));
        let size = (2 * self.cells.len()).next_power_of_two();
        self.start.clear();
        self.start.resize(size + 1, 0);
        for &c in &self.cells {
            self.start[hash(c, size - 1)] += 1;
        }
        let mut sum = 0;
        for s in &mut self.start {
            sum += *s;
            *s = sum;
        }
        self.entries.clear();
        self.entries.resize(self.cells.len(), 0);
        for (i, &c) in self.cells.iter().enumerate().rev() {
            let s = &mut self.start[hash(c, size - 1)];
            *s -= 1;
            self.entries[*s as usize] = i as u32;
        }
    }
    fn near(&self, c: [i32; 3], mut f: impl FnMut(usize)) {
        let mask = self.start.len() - 2;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let q = [c[0] + dx, c[1] + dy, c[2] + dz];
                    let h = hash(q, mask);
                    for &i in &self.entries[self.start[h] as usize..self.start[h + 1] as usize] {
                        if self.cells[i as usize] == q {
                            f(i as usize);
                        }
                    }
                }
            }
        }
    }
}

/// The cloth's surface as contact sees it, and the pairs near each other.
#[derive(Clone, Debug, Default)]
pub(crate) struct SelfContact {
    pub tris: Vec<[u32; 3]>,
    pub edges: Vec<[u32; 2]>,
    /// Vertices on some triangle.
    pub verts: Vec<u32>,
    pub rest: Vec<Vec3>,
    pub radius: f32,
    /// The query radius the pairs were gathered at.
    pub query: f32,
    pub pairs: Vec<Pair>,
    /// Each vertex's places in `pairs`, as `pair * 4 + corner`.
    pub start: Vec<u32>,
    pub of: Vec<u32>,
    pub anchor: Vec<Vec3>,
    grid: Grid,
    planes: Vec<(Vec3, [f32; 4])>,
    moved: Vec<f32>,
    /// Vertices some plane could stop.
    held: Vec<bool>,
}

impl SelfContact {
    pub fn new(tris: Vec<[u32; 3]>, rest: &[Vec3], radius: f32) -> SelfContact {
        let mut edges: Vec<[u32; 2]> = tris
            .iter()
            .flat_map(|t| (0..3).map(|k| [t[k], t[(k + 1) % 3]]))
            .map(|[a, b]| [a.min(b), a.max(b)])
            .collect();
        edges.sort_unstable();
        edges.dedup();
        let mut verts: Vec<u32> = tris.iter().flatten().copied().collect();
        verts.sort_unstable();
        verts.dedup();
        SelfContact {
            tris,
            edges,
            verts,
            rest: rest.to_vec(),
            radius,
            ..Default::default()
        }
    }

    /// Lists every pair closer than `query` at `x`.
    pub fn gather(&mut self, x: &[Vec3], query: f32) {
        self.query = query;
        self.anchor.clear();
        self.anchor.extend_from_slice(x);
        let mut pairs = std::mem::take(&mut self.pairs);
        let mut grid = std::mem::take(&mut self.grid);
        pairs.clear();
        let p = |i: u32| x[i as usize];
        let offer = |v: [u32; 4], edges: bool, out: &mut Vec<Pair>| {
            let mut pair = Pair {
                v,
                edges,
                radius: 0.0,
                apart: 0.0,
            };
            pair.apart = pair.gap(x).distance;
            if pair.apart < query {
                pair.radius = self.radius.min(0.5 * pair.gap(&self.rest).distance);
                out.push(pair);
            }
        };

        // vertices against triangles, by centroid
        let centre = |t: &[u32; 3]| (p(t[0]) + p(t[1]) + p(t[2])) / 3.0;
        // the ball round each
        let balls: Vec<(Vec3, f32)> = self
            .tris
            .iter()
            .map(|t| {
                let c = centre(t);
                let r = t
                    .iter()
                    .map(|&i| (p(i) - c).length_squared())
                    .fold(0.0, f32::max);
                (c, r.sqrt() + query)
            })
            .collect();
        let inv = 1.0 / (1.001 * balls.iter().map(|b| b.1).fold(query, f32::max));
        if !self.tris.is_empty() {
            grid.build(balls.iter().map(|b| b.0), inv);
            each(&self.verts, &mut pairs, |_, &i, out| {
                let at = p(i);
                grid.near(cell_of(at, inv), |t| {
                    let ([a, b, c], (o, r)) = (self.tris[t], balls[t]);
                    if (at - o).length_squared() < r * r && a != i && b != i && c != i {
                        offer([i, a, b, c], false, out);
                    }
                });
            });
        }

        // edges against edges, by midpoint
        let balls: Vec<(Vec3, f32)> = self
            .edges
            .iter()
            .map(|&[a, b]| ((p(a) + p(b)) * 0.5, 0.5 * ((p(b) - p(a)).length() + query)))
            .collect();
        let inv = 1.0 / (2.002 * balls.iter().map(|b| b.1).fold(query, f32::max));
        if !self.edges.is_empty() {
            grid.build(balls.iter().map(|b| b.0), inv);
            each(&self.edges, &mut pairs, |i, &[a, b], out| {
                let (o, r) = balls[i];
                grid.near(grid.cells[i], |j| {
                    let ([c, d], (q, s)) = (self.edges[j], balls[j]);
                    let near = j > i && (o - q).length_squared() < (r + s) * (r + s);
                    if near && a != c && a != d && b != c && b != d {
                        offer([a, b, c, d], true, out);
                    }
                });
            });
        }
        self.pairs = pairs;
        self.grid = grid;

        let n = x.len();
        self.start.clear();
        self.start.resize(n + 1, 0);
        for q in &self.pairs {
            for i in q.v {
                self.start[i as usize] += 1;
            }
        }
        let mut sum = 0;
        for s in &mut self.start {
            sum += *s;
            *s = sum;
        }
        self.of.clear();
        self.of.resize(4 * self.pairs.len(), 0);
        for (k, q) in self.pairs.iter().enumerate().rev() {
            for c in (0..4).rev() {
                let s = &mut self.start[q.v[c] as usize];
                *s -= 1;
                self.of[*s as usize] = (4 * k + c) as u32;
            }
        }
    }

    /// How far a vertex may be from where pairs were gathered.
    pub fn bound(&self) -> f32 {
        0.5 * RELAX * self.query
    }

    /// The farthest any vertex is from where pairs were gathered.
    pub fn strayed(&self, x: &[Vec3]) -> f32 {
        x.iter()
            .zip(&self.anchor)
            .map(|(x, a)| (*x - *a).length_squared())
            .fold(0.0, f32::max)
            .sqrt()
    }

    /// How far each vertex is from where pairs were gathered.
    pub fn moved(&self, x: &[Vec3], out: &mut Vec<f32>) {
        out.clear();
        out.extend(x.iter().zip(&self.anchor).map(|(x, a)| (*x - *a).length()));
    }

    /// Whether some vertex has used up nearly all of its bound.
    pub fn stale(&self, x: &[Vec3]) -> bool {
        self.anchor.len() != x.len() || self.strayed(x) > 0.9 * self.bound()
    }

    /// Cuts the move `d` from `x` so that no pair meets on the way.
    pub fn truncate(&mut self, x: &[Vec3], d: &mut [Vec3]) {
        self.planes.clear();
        // Pairs were `apart` when gathered, and their corners have moved only
        // so far since: most cannot be reached by this move, whatever their
        // plane is now.
        let mut moved = std::mem::take(&mut self.moved);
        self.moved(x, &mut moved);
        let long: Vec<f32> = d.iter().map(|d| d.length()).collect();
        let plane = |q: &Pair| {
            let [a, b, c, d] = q.v;
            let longest = (long[a as usize].max(long[b as usize]))
                .max(long[c as usize].max(long[d as usize]));
            if longest < room(0.499 * q.at_least(&moved)) {
                (Vec3::ZERO, [f32::MAX; 4])
            } else {
                q.divide(x)
            }
        };
        #[cfg(feature = "parallel")]
        {
            use rayon::prelude::*;
            self.pairs
                .par_iter()
                .with_min_len(512)
                .map(plane)
                .collect_into_vec(&mut self.planes);
        }
        #[cfg(not(feature = "parallel"))]
        self.planes.extend(self.pairs.iter().map(plane));
        self.moved = moved;
        self.held.clear();
        self.held.resize(d.len(), false);
        for (q, (_, s)) in self.pairs.iter().zip(&self.planes) {
            if s[0] != f32::MAX {
                for (&i, &s) in q.v.iter().zip(s) {
                    self.held[i as usize] |= s < long[i as usize];
                }
            }
        }
        let bound = self.bound();
        for i in 0..d.len() {
            let mut m = d[i];
            if m == Vec3::ZERO {
                continue;
            }
            let mine = if self.held[i] {
                &self.of[self.start[i] as usize..self.start[i + 1] as usize]
            } else {
                &[]
            };
            // how far past plane `r` the move goes, and the way out
            let past = |r: u32, m: Vec3| {
                let (n, s) = &self.planes[r as usize / 4];
                let k = r as usize % 4;
                let n = if self.pairs[r as usize / 4].first(k) {
                    *n
                } else {
                    -*n
                };
                (-m.dot(n), s[k], n)
            };
            // slide along the planes first: a vertex held only from moving
            // through its neighbour still moves past it
            for _ in 0..2 {
                for &r in mine {
                    let (into, room, n) = past(r, m);
                    if into > room && room >= 0.0 {
                        m += n * (into - room);
                    }
                }
            }
            // what still crosses one is shortened
            let mut t = 1.0f32;
            for &r in mine {
                let (into, room, _) = past(r, m);
                if room < 0.0 {
                    t = 0.0;
                } else if into > room {
                    t = t.min(room / into);
                }
            }
            m *= t;
            // and the vertex stays where unlisted pairs cannot reach it
            let a = x[i] - self.anchor[i];
            if (a + m).length_squared() > bound * bound {
                let (mm, am) = (m.length_squared(), a.dot(m));
                let c = (a.length_squared() - bound * bound).min(0.0);
                let root = (am * am - mm * c).max(0.0).sqrt();
                m *= ((root - am) / mm.max(1e-30)).clamp(0.0, 1.0) * 0.999;
            }
            d[i] = m;
        }
    }

    /// Edges that pass through triangles at `x`, by brute force over the
    /// grid: none, if truncation has done its work.
    pub fn intersections(&self, x: &[Vec3]) -> usize {
        let p = |i: u32| x[i as usize];
        let centre = |t: &[u32; 3]| (p(t[0]) + p(t[1]) + p(t[2])) / 3.0;
        let reach = self
            .tris
            .iter()
            .flat_map(|t| t.map(|i| (p(i) - centre(t)).length()))
            .fold(0.0, f32::max);
        let half = self
            .edges
            .iter()
            .map(|e| 0.5 * (p(e[1]) - p(e[0])).length())
            .fold(0.0, f32::max);
        if self.tris.is_empty() {
            return 0;
        }
        let inv = 1.0 / (1.001 * (reach + half));
        let mut grid = Grid::default();
        grid.build(self.tris.iter().map(centre), inv);
        let mut count = 0;
        for &[a, b] in &self.edges {
            grid.near(cell_of((p(a) + p(b)) * 0.5, inv), |t| {
                let t = self.tris[t];
                if !t.contains(&a) && !t.contains(&b) && crosses(p(a), p(b), t.map(p)) {
                    count += 1;
                }
            });
        }
        count
    }
}

/// Whether segment `a b` passes through a triangle, in double precision.
fn crosses(a: Vec3, b: Vec3, t: [Vec3; 3]) -> bool {
    type D = [f64; 3];
    let d = |v: Vec3| [v.x as f64, v.y as f64, v.z as f64];
    let sub = |a: D, b: D| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let vol = |a: D, b: D, c: D, e: D| {
        let (u, v, w) = (sub(b, a), sub(c, a), sub(e, a));
        u[0] * (v[1] * w[2] - v[2] * w[1]) - u[1] * (v[0] * w[2] - v[2] * w[0])
            + u[2] * (v[0] * w[1] - v[1] * w[0])
    };
    let (a, b, [p, q, r]) = (d(a), d(b), t.map(d));
    if vol(a, p, q, r) * vol(b, p, q, r) >= 0.0 {
        return false;
    }
    let s = [vol(a, b, p, q), vol(a, b, q, r), vol(a, b, r, p)];
    s.iter().all(|&v| v > 0.0) || s.iter().all(|&v| v < 0.0)
}
