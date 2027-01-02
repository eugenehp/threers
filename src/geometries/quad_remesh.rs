//! A surface made again of quads that run the way it does ([`quad_remesh`]).
//!
//! Two fields are laid over the surface first, as in Jakob and others'
//! *Instant Field-Aligned Meshes* (2015): which way the quads run at each
//! point, then where the nearest corner of one is, each made to agree with its
//! neighbours. The corners are then brought about by collapsing and flipping
//! edges of a mesh of the surface, none of which can tear it: what was closed
//! stays closed, and what had a hole keeps it.

use super::subdivision::Cage;
use crate::core::BufferGeometry;
use crate::flatten::opened;
use std::collections::{HashMap, HashSet};

type V3 = [f64; 3];

/// How to [`quad_remesh`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadRemeshOptions {
    /// About how many quads to make.
    pub quads: usize,
    /// An edge between faces that turn by more degrees than this stays an
    /// edge, with quads along it.
    pub crease_deg: f32,
    /// Quads only. Otherwise a few triangles and other shapes are left where
    /// that keeps the rest more regular.
    pub pure: bool,
    /// How often the result is evened out.
    pub smoothing: usize,
}

impl Default for QuadRemeshOptions {
    fn default() -> Self {
        Self {
            quads: 2000,
            crease_deg: 35.0,
            pure: true,
            smoothing: 12,
        }
    }
}

/// Why a mesh could not be made of quads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuadRemeshError {
    Empty,
    /// An edge has three faces or more, or two that face opposite ways.
    NotASurface,
}

impl std::fmt::Display for QuadRemeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QuadRemeshError::Empty => write!(f, "there is nothing to make quads of"),
            QuadRemeshError::NotASurface => write!(f, "more than two faces share an edge"),
        }
    }
}
impl std::error::Error for QuadRemeshError {}

/// Makes a mesh again of evenly sized quads that follow its shape and its
/// creases.
///
/// ```
/// use threers::geometries::{quad_remesh, QuadRemeshOptions, TorusGeometry};
///
/// let ring = TorusGeometry::new(1.0, 0.4, 24, 48, std::f32::consts::TAU);
/// let quads = quad_remesh(&ring, &QuadRemeshOptions { quads: 800, ..Default::default() })?;
/// assert!(quads.counts.iter().all(|&n| n == 4));
/// // To draw, or to subdivide and smooth.
/// let mesh = quads.to_geometry();
/// # Ok::<(), threers::geometries::QuadRemeshError>(())
/// ```
pub fn quad_remesh(
    geometry: &BufferGeometry,
    options: &QuadRemeshOptions,
) -> Result<Cage, QuadRemeshError> {
    let cage = geometry.subdivision_cage();
    let points: Vec<V3> = cage.positions.iter().map(|p| p.map(f64::from)).collect();
    let mut tris = Vec::new();
    let mut at = 0;
    for &n in &cage.counts {
        let face = &cage.indices[at..at + n as usize];
        at += n as usize;
        for k in 2..face.len() {
            tris.push([face[0], face[k - 1], face[k]].map(|i| i as usize));
        }
    }
    let size = |t: &[usize; 3]| {
        norm(cross(
            sub(points[t[1]], points[t[0]]),
            sub(points[t[2]], points[t[0]]),
        ))
    };
    tris.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0] && size(t).is_finite());
    let area: f64 = tris.iter().map(size).sum::<f64>() / 2.0;
    if tris.is_empty() || area <= 0.0 || !area.is_finite() {
        return Err(QuadRemeshError::Empty);
    }
    close_seams(&points, &mut tris);
    let (tris, from) =
        opened(&tris, &[], points.len()).map_err(|_| QuadRemeshError::NotASurface)?;
    let points: Vec<V3> = from.iter().map(|&i| points[i]).collect();

    // For quads only, each face is parted into as many as it has corners.
    let parts = if options.pure { 4.0 } else { 1.0 };
    let side = (area * parts / options.quads.max(1) as f64).sqrt();
    let mut mesh = Mesh::new(points, tris, options.crease_deg);
    let surface = Tree::new(mesh.tris.iter().map(|t| t.map(|i| mesh.p[i])).collect());
    let creases = mesh.crease.iter().map(|e| {
        let [a, b] = e.map(|i| mesh.p[i]);
        [a, b, b]
    });
    let mut creases: Vec<[V3; 3]> = creases.collect();
    // A set has no order of its own, and the result is to be the same twice.
    creases.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let creases = Tree::new(creases);
    let on = Onto { surface, creases };
    mesh.even(side / 3.0, &on);
    let fields = Fields::new(&mesh, side);
    mesh.gather(fields, side, &on);
    let mut faces = mesh.paired(side);
    if options.pure {
        faces = faces.parted(&on);
    }
    for _ in 0..options.smoothing {
        faces.smooth(&on);
    }
    Ok(faces.cage())
}

/// Joins points of open edges that are a rounding apart, as the two sides of a
/// seam often are.
fn close_seams(points: &[V3], tris: &mut Vec<[usize; 3]>) {
    let mut sides: HashMap<[usize; 2], usize> = HashMap::new();
    for t in tris.iter() {
        for k in 0..3 {
            *sides.entry(key(t[k], t[(k + 1) % 3])).or_default() += 1;
        }
    }
    let open = sides.iter().filter(|s| *s.1 == 1);
    let mut open: Vec<usize> = open.flat_map(|s| *s.0).collect();
    open.sort_unstable();
    open.dedup();
    let size = open
        .iter()
        .flat_map(|&i| points[i])
        .fold(0.0, |a: f64, c| a.max(c.abs()));
    let near = 1e-5 * size;
    if near <= 0.0 {
        return;
    }
    let cell = |p: V3| p.map(|c| (c / near).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut to: HashMap<usize, usize> = HashMap::new();
    for i in open {
        let c = cell(points[i]);
        let beside = (0..27).map(|k| [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1]);
        let found = beside
            .filter_map(|c| grid.get(&c))
            .flatten()
            .find(|&&j| dist(points[i], points[j]) <= near);
        match found {
            Some(&j) => {
                to.insert(i, j);
            }
            None => grid.entry(c).or_default().push(i),
        }
    }
    for t in tris.iter_mut() {
        *t = t.map(|i| to.get(&i).copied().unwrap_or(i));
    }
    tris.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    a.map(|c| c * s)
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn dist(a: V3, b: V3) -> f64 {
    norm(sub(a, b))
}
fn unit(a: V3) -> Option<V3> {
    let l = norm(a);
    (l > 1e-300 && l.is_finite()).then(|| scale(a, 1.0 / l))
}
/// `a` without what of it is along the unit `n`.
fn flat(a: V3, n: V3) -> V3 {
    sub(a, scale(n, dot(a, n)))
}
fn any_square(n: V3) -> V3 {
    let k = (0..3).fold(0, |m, k| if n[k].abs() < n[m].abs() { k } else { m });
    let mut e = [0.0; 3];
    e[k] = 1.0;
    unit(cross(n, e)).unwrap_or([1.0, 0.0, 0.0])
}
fn key(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}

// Finding the nearest point of the surface.

/// Triangles in boxes in boxes.
pub(crate) struct Tree {
    tris: Vec<[V3; 3]>,
    /// Each box, and its first half's number or else its triangles.
    nodes: Vec<(V3, V3, usize, usize)>,
}

impl Tree {
    pub(crate) fn new(mut tris: Vec<[V3; 3]>) -> Tree {
        let mut nodes = Vec::new();
        let n = tris.len();
        if n > 0 {
            nodes.push(([0.0; 3], [0.0; 3], 0, n));
            let mut stack = vec![(0, 0, n)];
            while let Some((node, from, to)) = stack.pop() {
                let own = &mut tris[from..to];
                let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
                for p in own.iter().flatten() {
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
                if to - from <= 4 {
                    nodes[node] = (lo, hi, from, to - from);
                    continue;
                }
                let wide = sub(hi, lo);
                let k = (0..3).fold(0, |m, k| if wide[k] > wide[m] { k } else { m });
                let half = own.len() / 2;
                let mid = |t: &[V3; 3]| t[0][k] + t[1][k] + t[2][k];
                own.select_nth_unstable_by(half, |a, b| mid(a).total_cmp(&mid(b)));
                let first = nodes.len();
                nodes[node] = (lo, hi, first, 0);
                nodes.extend([([0.0; 3], [0.0; 3], 0, 0); 2]);
                stack.push((first, from, from + half));
                stack.push((first + 1, from + half, to));
            }
        }
        Tree { tris, nodes }
    }

    /// Where the line from `a` to `b` first goes through a triangle, as a
    /// share of the way.
    pub(crate) fn first(&self, a: V3, b: V3) -> Option<f64> {
        let d = sub(b, a);
        let mut best: Option<f64> = None;
        let mut stack = if self.nodes.is_empty() {
            Vec::new()
        } else {
            vec![0]
        };
        while let Some(n) = stack.pop() {
            let (lo, hi, first, count) = self.nodes[n];
            let (mut from, mut to) = (0.0f64, best.unwrap_or(1.0));
            for k in 0..3 {
                if d[k] == 0.0 {
                    if a[k] < lo[k] || a[k] > hi[k] {
                        to = -1.0;
                    }
                    continue;
                }
                let (s, t) = ((lo[k] - a[k]) / d[k], (hi[k] - a[k]) / d[k]);
                from = from.max(s.min(t));
                to = to.min(s.max(t));
            }
            if from > to + 1e-12 {
                continue;
            }
            if count == 0 {
                stack.extend([first, first + 1]);
                continue;
            }
            for [p, q, r] in &self.tris[first..first + count] {
                let (e, f) = (sub(*q, *p), sub(*r, *p));
                let h = cross(d, f);
                let det = dot(e, h);
                if det.abs() < 1e-300 {
                    continue;
                }
                let s = sub(a, *p);
                let u = dot(s, h) / det;
                let g = cross(s, e);
                let v = dot(d, g) / det;
                let t = dot(f, g) / det;
                let hit = u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&t);
                if hit && best.is_none_or(|b| t < b) {
                    best = Some(t);
                }
            }
        }
        best
    }

    pub(crate) fn nearest(&self, p: V3) -> Option<V3> {
        let off = |n: usize| {
            let (lo, hi, ..) = self.nodes[n];
            let d = [0, 1, 2].map(|k| (lo[k] - p[k]).max(p[k] - hi[k]).max(0.0));
            dot(d, d)
        };
        let mut best = (f64::MAX, p);
        if self.nodes.is_empty() {
            return None;
        }
        let mut stack = vec![(off(0), 0)];
        while let Some((d, n)) = stack.pop() {
            if d >= best.0 {
                continue;
            }
            let (_, _, first, count) = self.nodes[n];
            if count > 0 {
                for t in &self.tris[first..first + count] {
                    let q = on_triangle(p, t);
                    let d = sub(p, q);
                    if dot(d, d) < best.0 {
                        best = (dot(d, d), q);
                    }
                }
            } else {
                let mut two = [(off(first), first), (off(first + 1), first + 1)];
                if two[0].0 < two[1].0 {
                    two.swap(0, 1);
                }
                stack.extend(two);
            }
        }
        Some(best.1)
    }
}

fn on_triangle(p: V3, t: &[V3; 3]) -> V3 {
    let [a, b, c] = *t;
    let n = cross(sub(b, a), sub(c, a));
    if let Some(n) = unit(n) {
        let q = flat(sub(p, a), n);
        let q = add(a, q);
        let inside = (0..3).all(|k| {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            dot(cross(sub(v, u), sub(q, u)), n) >= 0.0
        });
        if inside {
            return q;
        }
    }
    let on = |a: V3, b: V3| {
        let d = sub(b, a);
        let l = dot(d, d);
        let s = if l > 0.0 { dot(sub(p, a), d) / l } else { 0.0 };
        add(a, scale(d, s.clamp(0.0, 1.0)))
    };
    let sides = [on(a, b), on(b, c), on(c, a)];
    let far = |q: &V3| dist(*q, p);
    sides
        .into_iter()
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .unwrap_or(a)
}

struct Onto {
    surface: Tree,
    creases: Tree,
}

/// How free a point is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Hold {
    Free,
    /// It stays on its crease.
    Crease,
    /// Where creases meet, end or turn: it stays.
    Corner,
}

impl Onto {
    fn put(&self, p: V3, hold: Hold) -> V3 {
        match hold {
            Hold::Free => self.surface.nearest(p).unwrap_or(p),
            Hold::Crease => self.creases.nearest(p).unwrap_or(p),
            Hold::Corner => p,
        }
    }
}

// The working mesh.

/// Triangles that can be changed one edge at a time.
struct Mesh {
    p: Vec<V3>,
    hold: Vec<Hold>,
    /// `usize::MAX` three times where one was taken away.
    tris: Vec<[usize; 3]>,
    /// The triangles at each point.
    on: Vec<Vec<usize>>,
    crease: HashSet<[usize; 2]>,
}

const GONE: [usize; 3] = [usize::MAX; 3];

impl Mesh {
    fn new(p: Vec<V3>, tris: Vec<[usize; 3]>, crease_deg: f32) -> Mesh {
        let mut on = vec![Vec::new(); p.len()];
        for (i, t) in tris.iter().enumerate() {
            t.iter().for_each(|&v| on[v].push(i));
        }
        let mut m = Mesh {
            hold: vec![Hold::Free; p.len()],
            p,
            tris,
            on,
            crease: HashSet::new(),
        };
        let least = f64::from(crease_deg).to_radians().cos();
        for [a, b] in m.edges() {
            let own = m.beside(a, b);
            let sharp = match own[..] {
                [s, t] => match (unit(m.normal(s)), unit(m.normal(t))) {
                    (Some(s), Some(t)) => dot(s, t) < least,
                    // One without a face of its own has no say.
                    _ => false,
                },
                _ => true,
            };
            if sharp {
                m.crease.insert([a, b]);
            }
        }
        let mut along: Vec<Vec<usize>> = vec![Vec::new(); m.p.len()];
        for &[a, b] in &m.crease {
            along[a].push(b);
            along[b].push(a);
        }
        for (i, on) in along.iter().enumerate() {
            m.hold[i] = match on[..] {
                [] => Hold::Free,
                [a, b] => {
                    let way = |j: usize| unit(sub(m.p[j], m.p[i])).unwrap_or([0.0; 3]);
                    // A turn of more than 50 degrees.
                    if dot(way(a), way(b)) > -0.64 {
                        Hold::Corner
                    } else {
                        Hold::Crease
                    }
                }
                _ => Hold::Corner,
            };
        }
        m
    }

    fn normal(&self, t: usize) -> V3 {
        let [a, b, c] = self.tris[t].map(|i| self.p[i]);
        cross(sub(b, a), sub(c, a))
    }

    /// Every edge once, in order.
    fn edges(&self) -> Vec<[usize; 2]> {
        let mut out = Vec::with_capacity(self.tris.len() * 3 / 2);
        for t in self.tris.iter().filter(|t| **t != GONE) {
            for k in 0..3 {
                out.push(key(t[k], t[(k + 1) % 3]));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn beside(&self, a: usize, b: usize) -> Vec<usize> {
        let own = self.on[a].iter().copied();
        own.filter(|&t| self.tris[t].contains(&b)).collect()
    }

    fn around(&self, a: usize) -> Vec<usize> {
        let own = self.on[a].iter().flat_map(|&t| self.tris[t]);
        let mut out: Vec<usize> = own.filter(|&b| b != a).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn third(&self, t: usize, a: usize, b: usize) -> usize {
        let t = self.tris[t];
        if t[0] != a && t[0] != b {
            t[0]
        } else if t[1] != a && t[1] != b {
            t[1]
        } else {
            t[2]
        }
    }

    fn split(&mut self, a: usize, b: usize, on: &Onto) {
        let m = self.p.len();
        let creased = self.crease.remove(&key(a, b));
        let hold = if creased { Hold::Crease } else { Hold::Free };
        let mid = scale(add(self.p[a], self.p[b]), 0.5);
        self.p.push(on.put(mid, hold));
        self.hold.push(hold);
        self.on.push(Vec::new());
        if creased {
            self.crease.insert(key(a, m));
            self.crease.insert(key(m, b));
        }
        for t in self.beside(a, b) {
            let mut other = self.tris[t];
            other.iter_mut().filter(|v| **v == a).for_each(|v| *v = m);
            let mine = &mut self.tris[t];
            mine.iter_mut().filter(|v| **v == b).for_each(|v| *v = m);
            let new = self.tris.len();
            self.tris.push(other);
            self.on[b].retain(|&s| s != t);
            self.on[b].push(new);
            let c = self.third(t, a, m);
            self.on[c].push(new);
            self.on[m].extend([t, new]);
        }
    }

    /// Takes `b` into `a`, at `to`, unless that would tear, fold or pinch the
    /// surface or lose a crease.
    fn collapse(&mut self, a: usize, b: usize, to: V3) -> bool {
        let edge = key(a, b);
        let along = self.crease.contains(&edge);
        let (ha, hb) = (self.hold[a], self.hold[b]);
        if hb > ha || hb == Hold::Corner || (hb == Hold::Crease && !along) {
            return false;
        }
        let own = self.beside(a, b);
        // All that both touch are the far corners of what they share.
        let near = self.around(a);
        let mut both = self.around(b);
        both.retain(|v| near.binary_search(v).is_ok());
        if both.len() != own.len() || own.is_empty() {
            return false;
        }
        // What is left has to be a surface yet.
        for &t in &own {
            let c = self.third(t, a, b);
            let open = self.on[c].iter().any(|&s| {
                let t = self.tris[s];
                (0..3).any(|k| {
                    let e = (t[k], t[(k + 1) % 3]);
                    (e.0 == c || e.1 == c) && self.beside(e.0, e.1).len() == 1
                })
            });
            if self.on[c].len() < if open { 2 } else { 4 } {
                return false;
            }
        }
        if hb == Hold::Crease {
            for c in self.around(b) {
                if c != a && self.crease.contains(&key(b, c)) && self.crease.contains(&key(a, c)) {
                    return false;
                }
            }
        }
        for v in [a, b] {
            for &t in &self.on[v] {
                if own.contains(&t) {
                    continue;
                }
                let before = self.normal(t);
                let q = self.tris[t].map(|i| if i == a || i == b { to } else { self.p[i] });
                let after = cross(sub(q[1], q[0]), sub(q[2], q[0]));
                let (l, m) = (norm(before), norm(after));
                let longest = (0..3)
                    .map(|k| dist(q[k], q[(k + 1) % 3]))
                    .fold(0.0, f64::max);
                // One that was a line already cannot turn over.
                if m <= 1e-3 * longest * longest || (l > 0.0 && dot(before, after) < 0.2 * l * m) {
                    return false;
                }
            }
        }
        self.crease.remove(&edge);
        if hb == Hold::Crease {
            for c in self.around(b) {
                if self.crease.remove(&key(b, c)) {
                    self.crease.insert(key(a, c));
                }
            }
        }
        for t in own {
            for v in self.tris[t] {
                self.on[v].retain(|&s| s != t);
            }
            self.tris[t] = GONE;
        }
        for t in std::mem::take(&mut self.on[b]) {
            self.tris[t]
                .iter_mut()
                .filter(|v| **v == b)
                .for_each(|v| *v = a);
            self.on[a].push(t);
        }
        self.p[a] = to;
        true
    }

    /// Turns an edge to join the other two corners, where that makes its
    /// triangles less thin.
    fn flip(&mut self, a: usize, b: usize) -> bool {
        if self.crease.contains(&key(a, b)) {
            return false;
        }
        let [s, t] = self.beside(a, b)[..] else {
            return false;
        };
        let (c, d) = (self.third(s, a, b), self.third(t, a, b));
        let angle = |at: usize| {
            let (u, v) = (sub(self.p[a], self.p[at]), sub(self.p[b], self.p[at]));
            norm(cross(u, v)).atan2(dot(u, v))
        };
        if angle(c) + angle(d) <= std::f64::consts::PI + 1e-3 {
            return false;
        }
        if c == d || !self.beside(c, d).is_empty() || self.on[a].len() < 4 || self.on[b].len() < 4 {
            return false;
        }
        // `s` goes a, b, c or b, a, c.
        let k = self.tris[s].iter().position(|v| *v == a).unwrap_or(0);
        let ahead = self.tris[s][(k + 1) % 3] == b;
        let (one, two) = if ahead {
            ([a, d, c], [d, b, c])
        } else {
            ([a, c, d], [d, c, b])
        };
        let (ns, nt) = (self.normal(s), self.normal(t));
        let new = |t: [usize; 3]| {
            let [p, q, r] = t.map(|i| self.p[i]);
            cross(sub(q, p), sub(r, p))
        };
        let up = add(ns, nt);
        let fine = |n: V3| dot(n, up) > 0.5 * norm(n) * norm(up);
        if !fine(new(one)) || !fine(new(two)) {
            return false;
        }
        self.tris[s] = one;
        self.tris[t] = two;
        self.on[b].retain(|&x| x != s);
        self.on[a].retain(|&x| x != t);
        self.on[c].push(t);
        self.on[d].push(s);
        true
    }

    /// Flips until no edge is better the other way.
    fn relax(&mut self) {
        for _ in 0..8 {
            let edges = self.edges();
            let turned = edges.into_iter().filter(|e| self.flip(e[0], e[1])).count();
            if turned == 0 {
                break;
            }
        }
    }

    /// Triangles all of a size, on the same surface.
    fn even(&mut self, side: f64, on: &Onto) {
        for round in 0..6 {
            // The long first ones make more, so as often as it takes.
            for _ in 0..24 {
                let mut long: Vec<(f64, [usize; 2])> = self
                    .edges()
                    .into_iter()
                    .map(|e| (dist(self.p[e[0]], self.p[e[1]]), e))
                    .filter(|e| e.0 > 1.4 * side)
                    .collect();
                if long.is_empty() {
                    break;
                }
                long.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (_, [a, b]) in long {
                    if !self.beside(a, b).is_empty() {
                        self.split(a, b, on);
                    }
                }
            }
            for [a, b] in self.edges() {
                if self.on[a].is_empty() || self.on[b].is_empty() {
                    continue;
                }
                if dist(self.p[a], self.p[b]) < 0.7 * side && !self.beside(a, b).is_empty() {
                    self.merge(a, b, None);
                }
            }
            self.relax();
            if round < 5 {
                self.drift(on);
            }
        }
    }

    /// Collapses an edge into whichever end is held more, at `to` or half way
    /// where neither is.
    fn merge(&mut self, a: usize, b: usize, to: Option<V3>) -> Option<usize> {
        let (a, b) = if self.hold[b] > self.hold[a] {
            (b, a)
        } else {
            (a, b)
        };
        let half = scale(add(self.p[a], self.p[b]), 0.5);
        let to = if self.hold[a] > self.hold[b] || self.hold[a] == Hold::Corner {
            self.p[a]
        } else {
            to.unwrap_or(half)
        };
        self.collapse(a, b, to).then_some(a)
    }

    /// Every point towards the middle of its neighbours, along the surface.
    fn drift(&mut self, on: &Onto) {
        for v in 0..self.p.len() {
            if self.on[v].is_empty() || self.hold[v] == Hold::Corner {
                continue;
            }
            let mut near = self.around(v);
            if self.hold[v] == Hold::Crease {
                near.retain(|&w| self.crease.contains(&key(v, w)));
            }
            let mid = near.iter().fold([0.0; 3], |a, &w| add(a, self.p[w]));
            let mid = scale(mid, 1.0 / near.len() as f64);
            let to = on.put(scale(add(mid, self.p[v]), 0.5), self.hold[v]);
            let folds = self.on[v].iter().any(|&t| {
                let q = self.tris[t].map(|i| if i == v { to } else { self.p[i] });
                let after = cross(sub(q[1], q[0]), sub(q[2], q[0]));
                let before = self.normal(t);
                dot(before, after) < 0.5 * norm(before) * norm(after)
            });
            if !folds {
                self.p[v] = to;
            }
        }
    }
}

// Which way quads run, and where their corners are.

/// How often neighbours are brought to agree at each level.
const SWEEPS: usize = 12;

/// One level of the surface, each coarser than the last.
struct Level {
    p: Vec<V3>,
    n: Vec<V3>,
    area: Vec<f64>,
    near: Vec<Vec<usize>>,
    /// Where a crease goes, which quads run along.
    way: Vec<Option<V3>>,
    fixed: Vec<bool>,
    /// Which point of the next level each is part of.
    up: Vec<usize>,
}

/// The two fields at the finest level.
struct Fields {
    n: Vec<V3>,
    /// The way one side of a quad runs.
    q: Vec<V3>,
    /// The nearest corner.
    o: Vec<V3>,
    weight: Vec<f64>,
}

/// The same way as `a` as near as `b` can be turned by quarters, both ways.
fn turned(a: V3, na: V3, b: V3, nb: V3) -> (V3, V3) {
    let (at, bt) = (cross(na, a), cross(nb, b));
    let mut best = (f64::MIN, a, b);
    for x in [a, at] {
        for y in [b, bt] {
            let d = dot(x, y);
            if d.abs() > best.0 {
                best = (d.abs(), x, if d < 0.0 { scale(y, -1.0) } else { y });
            }
        }
    }
    (best.1, best.2)
}

/// Where the two planes that points lie in come together, between them.
fn middle(p: V3, n: V3, q: V3, m: V3) -> V3 {
    let c = dot(n, m);
    let (np, nq, mp, mq) = (dot(n, p), dot(n, q), dot(m, p), dot(m, q));
    let by = 1.0 / (1.0 - c * c + 1e-4);
    let a = 2.0 * (nq - np - c * (mp - mq)) * by;
    let b = 2.0 * (mp - mq - c * (nq - np)) * by;
    let half = scale(add(p, q), 0.5);
    sub(half, scale(add(scale(n, a), scale(m, b)), 0.25))
}

/// A point with its two fields.
#[derive(Clone, Copy)]
struct Spot {
    p: V3,
    n: V3,
    q: V3,
    o: V3,
}

/// The corners nearest to between two points as each has them, and how many
/// sides each is from its own.
fn corners(a: &Spot, b: &Spot, side: f64) -> ([V3; 2], [[i64; 2]; 2]) {
    let mid = middle(a.p, a.n, b.p, b.n);
    let near = |s: &Spot| {
        let t = cross(s.n, s.q);
        let d = sub(mid, s.o);
        let i = [dot(d, s.q), dot(d, t)].map(|d| (d / side).floor());
        [0, 1, 2, 3].map(|k| {
            let i = [i[0] + (k & 1) as f64, i[1] + (k >> 1) as f64];
            let o = add(s.o, add(scale(s.q, i[0] * side), scale(t, i[1] * side)));
            (o, i.map(|c| c as i64))
        })
    };
    let (x, y) = (near(a), near(b));
    let mut best = (f64::MAX, x[0], y[0]);
    for u in x {
        for v in y {
            let d = sub(u.0, v.0);
            if dot(d, d) < best.0 {
                best = (dot(d, d), u, v);
            }
        }
    }
    ([best.1 .0, best.2 .0], [best.1 .1, best.2 .1])
}

impl Level {
    fn new(m: &Mesh) -> (Level, Vec<usize>) {
        let used: Vec<usize> = (0..m.p.len()).filter(|&v| !m.on[v].is_empty()).collect();
        let mut number = vec![usize::MAX; m.p.len()];
        used.iter().enumerate().for_each(|(i, &v)| number[v] = i);
        let mut l = Level {
            p: used.iter().map(|&v| m.p[v]).collect(),
            n: Vec::new(),
            area: Vec::new(),
            near: Vec::new(),
            way: Vec::new(),
            fixed: Vec::new(),
            up: Vec::new(),
        };
        for &v in &used {
            let sum = m.on[v].iter().fold([0.0; 3], |a, &t| {
                // By the angle there, which does not depend on how the
                // surface happens to be divided.
                let k = m.tris[t].iter().position(|i| *i == v).unwrap_or(0);
                let [p, q, r] = [0, 1, 2].map(|j| m.p[m.tris[t][(k + j) % 3]]);
                let (e, f) = (sub(q, p), sub(r, p));
                let n = cross(e, f);
                let angle = norm(n).atan2(dot(e, f));
                add(a, scale(unit(n).unwrap_or([0.0; 3]), angle))
            });
            let n = unit(sum).unwrap_or([0.0, 0.0, 1.0]);
            let near = m.around(v);
            let area = m.on[v].iter().map(|&t| norm(m.normal(t))).sum::<f64>();
            let along: Vec<usize> = near
                .iter()
                .copied()
                .filter(|&w| m.crease.contains(&key(v, w)))
                .collect();
            let way = match (m.hold[v], &along[..]) {
                (Hold::Crease, [a, b]) => unit(flat(sub(m.p[*b], m.p[*a]), n)),
                _ => None,
            };
            l.n.push(n);
            l.area.push(area.max(1e-300));
            l.near.push(near.iter().map(|&w| number[w]).collect());
            l.way.push(way);
            l.fixed.push(m.hold[v] == Hold::Corner);
        }
        (l, used)
    }

    /// About half as many points, each two neighbours that are most alike.
    fn coarser(&mut self) -> Level {
        let n = self.p.len();
        let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
        for i in 0..n {
            for &j in self.near[i].iter().filter(|j| **j > i) {
                let r = self.area[i] / self.area[j];
                pairs.push((dot(self.n[i], self.n[j]) * r.min(1.0 / r), i, j));
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let mut up = vec![usize::MAX; n];
        let mut own: Vec<Vec<usize>> = Vec::new();
        for (_, i, j) in pairs {
            if up[i] == usize::MAX && up[j] == usize::MAX {
                (up[i], up[j]) = (own.len(), own.len());
                own.push(vec![i, j]);
            }
        }
        for (i, u) in up.iter_mut().enumerate() {
            if *u == usize::MAX {
                *u = own.len();
                own.push(vec![i]);
            }
        }
        let mut out = Level {
            p: Vec::new(),
            n: Vec::new(),
            area: Vec::new(),
            near: Vec::new(),
            way: Vec::new(),
            fixed: Vec::new(),
            up: Vec::new(),
        };
        for (k, own) in own.iter().enumerate() {
            let area: f64 = own.iter().map(|&i| self.area[i]).sum();
            let mean = |v: &[V3]| {
                let sum = own
                    .iter()
                    .fold([0.0; 3], |a, &i| add(a, scale(v[i], self.area[i])));
                scale(sum, 1.0 / area)
            };
            let normal = unit(mean(&self.n)).unwrap_or(self.n[own[0]]);
            let held = own
                .iter()
                .find(|&&i| self.fixed[i] || self.way[i].is_some());
            // One that is held brings its place along.
            out.p.push(held.map_or(mean(&self.p), |&i| self.p[i]));
            out.n.push(normal);
            out.area.push(area);
            let way = own.iter().find_map(|&i| self.way[i]);
            out.way.push(way.and_then(|w| unit(flat(w, normal))));
            out.fixed.push(own.iter().any(|&i| self.fixed[i]));
            let near = own.iter().flat_map(|&i| &self.near[i]).map(|&j| up[j]);
            let mut near: Vec<usize> = near.filter(|&j| j != k).collect();
            near.sort_unstable();
            near.dedup();
            out.near.push(near);
        }
        self.up = up;
        out
    }

    fn agree_ways(&self, q: &mut [V3]) {
        for i in 0..q.len() {
            if self.way[i].is_some() {
                continue;
            }
            let n = self.n[i];
            let (mut sum, mut weight) = (q[i], 0.0);
            for &j in &self.near[i] {
                let (a, b) = turned(sum, n, q[j], self.n[j]);
                let next = flat(add(scale(a, weight), b), n);
                weight += 1.0;
                if let Some(u) = unit(next) {
                    sum = u;
                }
            }
            q[i] = sum;
        }
    }

    fn agree_corners(&self, q: &[V3], o: &mut [V3], side: f64) {
        for i in 0..o.len() {
            if self.fixed[i] {
                continue;
            }
            let mut me = Spot {
                p: self.p[i],
                n: self.n[i],
                q: q[i],
                o: o[i],
            };
            let mut weight = 0.0;
            for &j in &self.near[i] {
                let other = Spot {
                    p: self.p[j],
                    n: self.n[j],
                    q: q[j],
                    o: o[j],
                };
                let ([a, b], _) = corners(&me, &other, side);
                let sum = scale(add(scale(a, weight), b), 1.0 / (weight + 1.0));
                weight += 1.0;
                me.o = sub(sum, scale(me.n, dot(me.n, sub(sum, me.p))));
            }
            // On a crease, only along it.
            if let Some(w) = self.way[i] {
                me.o = add(me.p, scale(w, dot(sub(me.o, me.p), w)));
            }
            // The one of all its corners that is nearest.
            let d = sub(me.p, me.o);
            let t = cross(me.n, me.q);
            let [a, b] = [me.q, t].map(|w| (dot(d, w) / side).round() * side);
            o[i] = add(me.o, add(scale(me.q, a), scale(t, b)));
        }
    }
}

impl Fields {
    fn new(m: &Mesh, side: f64) -> Fields {
        let (first, used) = Level::new(m);
        let mut levels = vec![first];
        while levels[levels.len() - 1].p.len() > 8 && levels.len() < 40 {
            let last = levels.len() - 1;
            let next = levels[last].coarser();
            if next.p.len() as f64 > 0.95 * levels[last].p.len() as f64 {
                break;
            }
            levels.push(next);
        }
        let last = &levels[levels.len() - 1];
        let start = |l: &Level, i: usize, q: V3| {
            l.way[i]
                .or_else(|| unit(flat(q, l.n[i])))
                .unwrap_or_else(|| any_square(l.n[i]))
        };
        let mut q: Vec<V3> = (0..last.p.len())
            .map(|i| start(last, i, any_square(last.n[i])))
            .collect();
        for k in (0..levels.len()).rev() {
            let l = &levels[k];
            if k + 1 < levels.len() {
                q = (0..l.p.len()).map(|i| start(l, i, q[l.up[i]])).collect();
            }
            for _ in 0..SWEEPS {
                l.agree_ways(&mut q);
            }
        }
        // The ways at every level, for the corners to be found by.
        let mut ways = vec![q];
        for k in 1..levels.len() {
            let (l, below) = (&levels[k], &levels[k - 1]);
            let mut q: Vec<Option<V3>> = vec![None; l.p.len()];
            for i in 0..below.p.len() {
                let j = below.up[i];
                q[j] = q[j].or(Some(ways[k - 1][i]));
            }
            let q = q.iter().enumerate();
            let q = q.map(|(j, q)| start(l, j, q.unwrap_or(l.n[j])));
            ways.push(q.collect());
        }
        let mut o = levels[levels.len() - 1].p.clone();
        for k in (0..levels.len()).rev() {
            let l = &levels[k];
            if k + 1 < levels.len() {
                o = (0..l.p.len())
                    .map(|i| {
                        if l.fixed[i] {
                            return l.p[i];
                        }
                        let o = o[l.up[i]];
                        sub(o, scale(l.n[i], dot(l.n[i], sub(o, l.p[i]))))
                    })
                    .collect();
            }
            for _ in 0..SWEEPS {
                l.agree_corners(&ways[k], &mut o, side);
            }
        }
        // By the mesh's own numbers.
        let mut out = Fields {
            n: vec![[0.0; 3]; m.p.len()],
            q: vec![[0.0; 3]; m.p.len()],
            o: m.p.clone(),
            weight: vec![1.0; m.p.len()],
        };
        for (i, &v) in used.iter().enumerate() {
            out.n[v] = levels[0].n[i];
            out.q[v] = ways[0][i];
            out.o[v] = o[i];
        }
        out
    }

    fn spot(&self, m: &Mesh, v: usize) -> Spot {
        Spot {
            p: m.p[v],
            n: self.n[v],
            q: self.q[v],
            o: self.o[v],
        }
    }

    /// How many sides apart two neighbours' corners are each way, and how far
    /// they are from agreeing on it.
    fn apart(&self, m: &Mesh, a: usize, b: usize, side: f64) -> ([i64; 2], f64) {
        let (mut x, mut y) = (self.spot(m, a), self.spot(m, b));
        (x.q, y.q) = turned(x.q, x.n, y.q, y.n);
        let ([p, q], [i, j]) = corners(&x, &y, side);
        ([0, 1].map(|k| (i[k] - j[k]).abs()), dist(p, q))
    }
}

impl Mesh {
    /// Brings points of the same corner together, there.
    fn gather(&mut self, mut f: Fields, side: f64, on: &Onto) {
        for _ in 0..12 {
            let mut same: Vec<(f64, [usize; 2])> = Vec::new();
            for [a, b] in self.edges() {
                let (apart, off) = f.apart(self, a, b, side);
                if apart == [0, 0] {
                    same.push((off, [a, b]));
                }
            }
            same.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut done = 0;
            for (_, [a, b]) in same {
                if self.on[a].is_empty() || self.on[b].is_empty() || self.beside(a, b).is_empty() {
                    continue;
                }
                if f.apart(self, a, b, side).0 != [0, 0] {
                    continue;
                }
                let (wa, wb) = (f.weight[a], f.weight[b]);
                let share = wb / (wa + wb);
                let o = add(scale(f.o[a], 1.0 - share), scale(f.o[b], share));
                let hold = self.hold[a].max(self.hold[b]);
                // Nearer to where it goes at last, if it can; else half way.
                let there = on.put(o, hold);
                let first = self.merge(a, b, Some(there));
                let Some(kept) = first.or_else(|| self.merge(a, b, None)) else {
                    continue;
                };
                let other = if kept == a { b } else { a };
                f.o[kept] = if self.hold[kept] == Hold::Free {
                    o
                } else {
                    self.p[kept]
                };
                if self.hold[kept] == Hold::Free {
                    let (_, q) = turned(f.q[kept], f.n[kept], f.q[other], f.n[other]);
                    let n = add(scale(f.n[kept], wa), scale(f.n[other], wb));
                    f.n[kept] = unit(n).unwrap_or(f.n[kept]);
                    let q = flat(add(f.q[kept], q), f.n[kept]);
                    f.q[kept] = unit(q).unwrap_or_else(|| any_square(f.n[kept]));
                }
                f.weight[kept] = wa + wb;
                done += 1;
            }
            self.relax();
            if done == 0 {
                break;
            }
        }
        // To their corners, those that can.
        for v in 0..self.p.len() {
            if self.on[v].is_empty() || self.hold[v] == Hold::Corner {
                continue;
            }
            let to = on.put(f.o[v], self.hold[v]);
            if dist(to, self.p[v]) > side {
                continue;
            }
            let folds = self.on[v].iter().any(|&t| {
                let q = self.tris[t].map(|i| if i == v { to } else { self.p[i] });
                let after = cross(sub(q[1], q[0]), sub(q[2], q[0]));
                let before = self.normal(t);
                dot(before, after) <= 0.3 * norm(before) * norm(after)
            });
            if !folds {
                self.p[v] = to;
            }
        }
        // What is left between is too short to be a side.
        for _ in 0..4 {
            let mut done = 0;
            for [a, b] in self.edges() {
                let short = dist(self.p[a], self.p[b]) < 0.45 * side;
                if short && !self.beside(a, b).is_empty() && self.merge(a, b, None).is_some() {
                    done += 1;
                }
            }
            self.relax();
            if done == 0 {
                break;
            }
        }
    }

    /// Triangles two by two, the squarest pairs first.
    fn paired(&self, side: f64) -> Faces {
        let mut pairs: Vec<(f64, [usize; 2])> = Vec::new();
        for [a, b] in self.edges() {
            if self.crease.contains(&[a, b]) {
                continue;
            }
            let [s, t] = self.beside(a, b)[..] else {
                continue;
            };
            let (c, d) = (self.third(s, a, b), self.third(t, a, b));
            let q = [a, c, b, d].map(|i| self.p[i]);
            let n = unit(add(self.normal(s), self.normal(t)));
            let mut worst: f64 = 0.0;
            for k in 0..4 {
                let (u, v) = (sub(q[(k + 3) % 4], q[k]), sub(q[(k + 1) % 4], q[k]));
                let mut angle = norm(cross(u, v)).atan2(dot(u, v));
                // Bent inwards there.
                if let Some(n) = n
                    && dot(cross(u, v), n) * dot(cross(sub(q[1], q[0]), sub(q[2], q[0])), n) > 0.0
                {
                    angle = std::f64::consts::TAU - angle;
                }
                worst = worst.max((angle - std::f64::consts::FRAC_PI_2).abs());
            }
            if worst < 1.2 {
                // Of those as square, the longest diagonal is the one to go.
                pairs.push((worst - 0.05 * dist(q[0], q[2]) / side, [s, t]));
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut with = vec![usize::MAX; self.tris.len()];
        for (_, [s, t]) in &pairs {
            if with[*s] == usize::MAX && with[*t] == usize::MAX {
                (with[*s], with[*t]) = (*t, *s);
            }
        }
        // Two left over with a pair between them make two pairs.
        let mut can: Vec<Vec<usize>> = vec![Vec::new(); self.tris.len()];
        for (_, [s, t]) in &pairs {
            can[*s].push(*t);
            can[*t].push(*s);
        }
        for s in 0..self.tris.len() {
            if self.tris[s] == GONE || with[s] != usize::MAX {
                continue;
            }
            if let Some(way) = augment(s, &can, &with) {
                for w in way.chunks(2) {
                    (with[w[0]], with[w[1]]) = (w[1], w[0]);
                }
            }
        }
        let mut faces: Vec<Vec<usize>> = Vec::new();
        for (s, t) in self.tris.iter().enumerate().filter(|t| *t.1 != GONE) {
            let o = with[s];
            if o == usize::MAX {
                faces.push(t.to_vec());
            } else if s < o {
                let other = self.tris[o];
                let k = (0..3).find(|&k| !other.contains(&t[k])).unwrap_or(0);
                let far = other.into_iter().find(|v| !t.contains(v)).unwrap_or(t[0]);
                faces.push(vec![t[k], t[(k + 1) % 3], far, t[(k + 2) % 3]]);
            }
        }
        let mut f = Faces {
            p: self.p.clone(),
            hold: self.hold.clone(),
            crease: self.crease.clone(),
            faces,
        };
        f.undouble();
        f
    }
}

/// A way from one left over to another, going by turns over a pair that could
/// be and one that is. Short ones only, so that what is square stays so.
fn augment(from: usize, can: &[Vec<usize>], with: &[usize]) -> Option<Vec<usize>> {
    let mut back: HashMap<usize, usize> = HashMap::new();
    let mut seen: HashSet<usize> = HashSet::from([from]);
    let mut now = vec![from];
    for _ in 0..6 {
        let mut next = Vec::new();
        for &s in &now {
            for &t in &can[s] {
                if !seen.insert(t) {
                    continue;
                }
                back.insert(t, s);
                if with[t] == usize::MAX {
                    let mut way = vec![t];
                    let mut at = t;
                    loop {
                        let s = back[&at];
                        way.push(s);
                        if s == from {
                            return Some(way);
                        }
                        at = with[s];
                        way.push(at);
                    }
                }
                if seen.insert(with[t]) {
                    next.push(with[t]);
                }
            }
        }
        now = next;
    }
    None
}

// The faces made.

struct Faces {
    p: Vec<V3>,
    hold: Vec<Hold>,
    crease: HashSet<[usize; 2]>,
    faces: Vec<Vec<usize>>,
}

impl Faces {
    /// Two faces that share two sides in a row are one.
    fn undouble(&mut self) {
        loop {
            let mut on: Vec<Vec<usize>> = vec![Vec::new(); self.p.len()];
            for (i, f) in self.faces.iter().enumerate() {
                f.iter().for_each(|&v| on[v].push(i));
            }
            let mut used = vec![false; self.faces.len()];
            let mut any = false;
            for v in 0..on.len() {
                let [a, b] = on[v][..] else { continue };
                if self.hold[v] != Hold::Free || a == b || used[a] || used[b] {
                    continue;
                }
                let part = |f: &[usize]| {
                    let k = f.iter().position(|w| *w == v).unwrap_or(0);
                    let n = f.len();
                    (1..n).map(|j| f[(k + j) % n]).collect::<Vec<usize>>()
                };
                let (x, y) = (part(&self.faces[a]), part(&self.faces[b]));
                if x[0] != y[y.len() - 1] || x[x.len() - 1] != y[0] || x.len() + y.len() < 5 {
                    continue;
                }
                let mut one = x;
                one.extend(&y[1..y.len() - 1]);
                self.faces[a] = one;
                self.faces[b].clear();
                (used[a], used[b]) = (true, true);
                any = true;
            }
            self.faces.retain(|f| !f.is_empty());
            if !any {
                return;
            }
        }
    }

    /// Each face as quads about its middle.
    fn parted(&self, on: &Onto) -> Faces {
        let mut out = Faces {
            p: self.p.clone(),
            hold: self.hold.clone(),
            crease: HashSet::new(),
            faces: Vec::new(),
        };
        let mut half: HashMap<[usize; 2], usize> = HashMap::new();
        for f in &self.faces {
            let n = f.len();
            let sides: Vec<usize> = (0..n)
                .map(|k| {
                    let e = key(f[k], f[(k + 1) % n]);
                    *half.entry(e).or_insert_with(|| {
                        let creased = self.crease.contains(&e);
                        let hold = if creased { Hold::Crease } else { Hold::Free };
                        let mid = scale(add(self.p[e[0]], self.p[e[1]]), 0.5);
                        out.p.push(on.put(mid, hold));
                        out.hold.push(hold);
                        let m = out.p.len() - 1;
                        if creased {
                            out.crease.extend([key(e[0], m), key(e[1], m)]);
                        }
                        m
                    })
                })
                .collect();
            let sum = f.iter().fold([0.0; 3], |a, &v| add(a, self.p[v]));
            out.p.push(on.put(scale(sum, 1.0 / n as f64), Hold::Free));
            out.hold.push(Hold::Free);
            let c = out.p.len() - 1;
            for k in 0..n {
                out.faces
                    .push(vec![f[k], sides[k], c, sides[(k + n - 1) % n]]);
            }
        }
        out
    }

    /// Every point a step towards the middle of its neighbours, along the
    /// surface, unless that turns a face over.
    fn smooth(&mut self, on: &Onto) {
        let mut near: Vec<Vec<usize>> = vec![Vec::new(); self.p.len()];
        let mut own: Vec<Vec<usize>> = vec![Vec::new(); self.p.len()];
        for (i, f) in self.faces.iter().enumerate() {
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                near[a].push(b);
                near[b].push(a);
                own[a].push(i);
            }
        }
        for v in 0..self.p.len() {
            if self.hold[v] == Hold::Crease {
                near[v].retain(|&w| self.crease.contains(&key(v, w)));
            }
            if near[v].is_empty() || self.hold[v] == Hold::Corner {
                continue;
            }
            let sum = near[v].iter().fold([0.0; 3], |a, &w| add(a, self.p[w]));
            let mid = scale(sum, 1.0 / near[v].len() as f64);
            let to = on.put(scale(add(mid, self.p[v]), 0.5), self.hold[v]);
            let corner = |f: &[usize], to: V3| {
                let k = f.iter().position(|w| *w == v).unwrap_or(0);
                let n = f.len();
                // At it, and at both beside it.
                [0, 1, n - 1].map(|j| {
                    let at = |i: usize| {
                        let w = f[(k + j + i) % n];
                        if w == v {
                            to
                        } else {
                            self.p[w]
                        }
                    };
                    let (p, q, r) = (at(0), at(1), at(n - 1));
                    cross(sub(q, p), sub(r, p))
                })
            };
            let turns = own[v].iter().any(|&f| {
                let f = &self.faces[f];
                let (a, b) = (corner(f, self.p[v]), corner(f, to));
                (0..3).any(|k| dot(a[k], b[k]) < 0.0)
            });
            if !turns {
                self.p[v] = to;
            }
        }
    }

    fn cage(self) -> Cage {
        let mut number = vec![u32::MAX; self.p.len()];
        let mut out = Cage::default();
        for f in &self.faces {
            out.counts.push(f.len() as u32);
            for &v in f {
                if number[v] == u32::MAX {
                    number[v] = out.positions.len() as u32;
                    out.positions.push(self.p[v].map(|c| c as f32));
                }
                out.indices.push(number[v]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::{
        BoxGeometry, CylinderGeometry, PlaneGeometry, SphereGeometry, TeapotGeometry,
        TorusGeometry, TorusKnotGeometry,
    };

    struct Told {
        faces: usize,
        quads: usize,
        /// Edges with one face, and with more than two.
        open: usize,
        bad: usize,
        /// Points inside with other than four sides, as a share.
        odd: f64,
        /// The mean and the worst angle off square, in degrees.
        square: (f64, f64),
        /// The longest side over the mean.
        long: f64,
        euler: i64,
        area: f64,
    }

    fn told(c: &Cage) -> Told {
        let p: Vec<V3> = c.positions.iter().map(|p| p.map(f64::from)).collect();
        let mut edges: HashMap<[usize; 2], [usize; 2]> = HashMap::new();
        let mut at = 0;
        let (mut angles, mut quads, mut area) = (Vec::new(), 0, 0.0);
        for &n in &c.counts {
            let f: Vec<usize> = c.indices[at..at + n as usize]
                .iter()
                .map(|&i| i as usize)
                .collect();
            at += n as usize;
            quads += usize::from(n == 4);
            for k in 0..f.len() {
                let (a, b, z) = (f[k], f[(k + 1) % f.len()], f[(k + f.len() - 1) % f.len()]);
                edges.entry(key(a, b)).or_default()[usize::from(a > b)] += 1;
                let (u, v) = (sub(p[b], p[a]), sub(p[z], p[a]));
                angles.push((norm(cross(u, v)).atan2(dot(u, v)).to_degrees() - 90.0).abs());
            }
            for k in 2..f.len() {
                area += 0.5 * norm(cross(sub(p[f[k - 1]], p[f[0]]), sub(p[f[k]], p[f[0]])));
            }
        }
        let open: Vec<_> = edges.iter().filter(|e| e.1[0] + e.1[1] == 1).collect();
        let mut sides = vec![0; p.len()];
        let mut rim = vec![false; p.len()];
        edges.keys().flatten().for_each(|&v| sides[v] += 1);
        open.iter().flat_map(|e| e.0).for_each(|&v| rim[v] = true);
        let odd = (0..p.len()).filter(|&v| !rim[v] && sides[v] != 4).count();
        let l: Vec<f64> = edges.keys().map(|e| dist(p[e[0]], p[e[1]])).collect();
        let mean = l.iter().sum::<f64>() / l.len() as f64;
        Told {
            faces: c.counts.len(),
            quads,
            open: open.len(),
            bad: edges.values().filter(|e| e[0] > 1 || e[1] > 1).count(),
            odd: odd as f64 / p.len() as f64,
            square: (
                angles.iter().sum::<f64>() / angles.len() as f64,
                angles.iter().copied().fold(0.0, f64::max),
            ),
            long: l.iter().copied().fold(0.0, f64::max) / mean,
            euler: p.len() as i64 - edges.len() as i64 + c.counts.len() as i64,
            area,
        }
    }

    #[test]
    fn shapes_come_out_whole_and_square() {
        let shapes: Vec<(&str, BufferGeometry, i64, f64)> = vec![
            ("box", BoxGeometry::new(2.0, 1.0, 1.0), 2, 10.0),
            ("ball", SphereGeometry::new(1.0, 48, 24), 2, 12.56),
            (
                "ring",
                TorusGeometry::new(1.0, 0.4, 24, 64, std::f32::consts::TAU),
                0,
                15.79,
            ),
            (
                "can",
                CylinderGeometry::new(1.0, 1.0, 2.0, 48, 1, false, 0.0, std::f32::consts::TAU),
                2,
                18.8,
            ),
            (
                "knot",
                TorusKnotGeometry::new(1.0, 0.3, 160, 24, 2, 3),
                0,
                0.0,
            ),
        ];
        for (name, g, euler, area) in shapes {
            for quads in [600, 3000] {
                let o = QuadRemeshOptions {
                    quads,
                    ..Default::default()
                };
                let clock = std::time::Instant::now();
                let t = told(&quad_remesh(&g, &o).unwrap());
                let most = if quads < 1000 { 0.15 } else { 0.08 };
                println!(
                    "TIME {name} {quads}: {} in {:?}, odd {:.3}, off square {:.1} at most {:.1}, long {:.2} area {:.3} open {} bad {} euler {}",
                    t.faces, clock.elapsed(), t.odd, t.square.0, t.square.1, t.long, t.area, t.open, t.bad, t.euler
                );
                assert_eq!((t.quads, t.open, t.bad), (t.faces, 0, 0), "{name}");
                assert_eq!(t.euler, euler, "{name}");
                assert!(
                    t.faces as f64 > 0.7 * quads as f64 && (t.faces as f64) < 1.4 * quads as f64
                );
                assert!(
                    area == 0.0 || (t.area / area - 1.0).abs() < 0.03,
                    "{name} {}",
                    t.area
                );
                assert!(
                    t.odd < most && t.square.0 < 12.0,
                    "{name} {} {}",
                    t.odd,
                    t.square.0
                );
            }
        }
    }

    #[test]
    fn a_sheet_keeps_its_edge_and_its_corners() {
        let g: BufferGeometry = PlaneGeometry::new(3.0, 2.0);
        let o = QuadRemeshOptions {
            quads: 600,
            ..Default::default()
        };
        let c = quad_remesh(&g, &o).unwrap();
        let t = told(&c);
        println!("TIME sheet {} odd {} square {:?}", t.faces, t.odd, t.square);
        assert!((t.area - 6.0).abs() < 1e-5 && t.euler == 1 && t.bad == 0);
        assert!(t.odd < 0.01 && t.square.0 < 3.0);
        let has = |x: f32, y: f32| c.positions.iter().any(|p| p[0] == x && p[1] == y);
        assert!(has(1.5, 1.0) && has(-1.5, 1.0) && has(1.5, -1.0) && has(-1.5, -1.0));
    }

    #[test]
    fn what_is_no_surface_is_refused_and_the_rest_is_the_same_twice() {
        let o = QuadRemeshOptions {
            quads: 400,
            ..Default::default()
        };
        assert_eq!(
            quad_remesh(&BufferGeometry::new(), &o),
            Err(QuadRemeshError::Empty)
        );
        let g: BufferGeometry = TeapotGeometry::new(Default::default());
        match (quad_remesh(&g, &o), quad_remesh(&g, &o)) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (a, b) => assert_eq!(a, b),
        }
        // Not pure, but as whole.
        let g: BufferGeometry = SphereGeometry::new(1.0, 32, 16);
        let mixed = QuadRemeshOptions { pure: false, ..o };
        let t = told(&quad_remesh(&g, &mixed).unwrap());
        println!("TIME mixed {} of {} quads", t.quads, t.faces);
        assert!((t.open, t.bad, t.euler) == (0, 0, 2) && t.quads * 10 > t.faces * 8);
    }
}
