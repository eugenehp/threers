//! Subdivision surfaces as NURBS.
//!
//! Away from where other than four faces meet, a Catmull-Clark surface is a
//! bicubic B-spline, and each face of the cage is one patch of it exactly. At
//! the other corners it is an endless row of ever smaller patches. Those are
//! taken as far as the tolerance asks, and the last little piece is Loop and
//! Schaefer's approximation (*Approximating Catmull-Clark subdivision surfaces
//! with bicubic patches*, 2008), which has the surface's own corner points and
//! the same edge from both sides.

use super::{NurbsSurface, V3};
use crate::geometries::subdivision::{once, sharpness, sharpnesses, Cage, SubdivisionOptions};
use std::collections::HashMap;

/// Why a cage has no NURBS surfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubdError(pub String);

impl std::fmt::Display for SubdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SubdError {}

fn fail<T>(m: impl Into<String>) -> Result<T, SubdError> {
    Err(SubdError(m.into()))
}

/// The control points of a bicubic patch, by u and then v.
type Bezier = [[V3; 4]; 4];
type Box2 = [[f64; 2]; 2];

fn lerp(a: V3, b: V3, t: f64) -> V3 {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

/// A weighted mean.
fn mean(of: &[(f64, V3)]) -> V3 {
    let w: f64 = of.iter().map(|p| p.0).sum();
    [0, 1, 2].map(|k| of.iter().map(|p| p.0 * p.1[k]).sum::<f64>() / w)
}

/// The cage of a level, with what is sharp in it.
struct Net {
    cage: Cage,
    edges: HashMap<(u32, u32), f32>,
    vertices: Vec<f32>,
}

#[derive(Clone, Copy, PartialEq)]
enum At {
    Smooth,
    /// One crease ends here.
    Dart,
    Crease,
    Corner,
}

struct Around<'a> {
    net: &'a Net,
    corners: bool,
    /// The quads at each vertex, and which of their corners it is.
    quads: Vec<Vec<(usize, usize)>>,
    /// The quads at each edge.
    sides: HashMap<(u32, u32), Vec<usize>>,
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

impl<'a> Around<'a> {
    fn new(net: &'a Net, corners: bool) -> Around<'a> {
        let mut quads = vec![Vec::new(); net.cage.positions.len()];
        let mut sides: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (f, q) in net.cage.indices.as_chunks::<4>().0.iter().enumerate() {
            for k in 0..4 {
                quads[q[k] as usize].push((f, k));
                sides.entry(key(q[k], q[(k + 1) % 4])).or_default().push(f);
            }
        }
        Around {
            net,
            corners,
            quads,
            sides,
        }
    }

    fn quad(&self, f: usize) -> [u32; 4] {
        self.net.cage.indices.as_chunks::<4>().0[f]
    }

    fn p(&self, v: u32) -> V3 {
        self.net.cage.positions[v as usize].map(f64::from)
    }

    fn sharp(&self, a: u32, b: u32) -> bool {
        let e = key(a, b);
        self.sides[&e].len() != 2 || self.net.edges.get(&e).is_some_and(|s| *s > 0.0)
    }

    /// What is at the other ends of the sharp edges at a vertex.
    fn creases(&self, v: u32) -> Vec<u32> {
        let mut out = Vec::new();
        for &(f, k) in &self.quads[v as usize] {
            let q = self.quad(f);
            for w in [q[(k + 1) % 4], q[(k + 3) % 4]] {
                if self.sharp(v, w) && !out.contains(&w) {
                    out.push(w);
                }
            }
        }
        out
    }

    fn at(&self, v: u32) -> At {
        let alone = self.corners && self.quads[v as usize].len() == 1;
        match self.creases(v).len() {
            _ if self.net.vertices[v as usize] > 0.0 || alone => At::Corner,
            0 => At::Smooth,
            1 => At::Dart,
            2 => At::Crease,
            _ => At::Corner,
        }
    }

    /// How many quads are at a vertex on one side of its creases, this one
    /// among them.
    fn sector(&self, f: usize, v: u32) -> usize {
        let mut seen = vec![f];
        let mut n = 0;
        while n < seen.len() {
            let q = self.quad(seen[n]);
            let k = q.iter().position(|x| *x == v).unwrap();
            for w in [q[(k + 1) % 4], q[(k + 3) % 4]] {
                if !self.sharp(v, w) {
                    for &g in &self.sides[&key(v, w)] {
                        if !seen.contains(&g) {
                            seen.push(g);
                        }
                    }
                }
            }
            n += 1;
        }
        seen.len()
    }

    /// Whether the surface is a B-spline in this corner of a quad.
    fn regular(&self, f: usize, v: u32) -> bool {
        let n = self.sector(f, v);
        match self.at(v) {
            At::Smooth => n == 4,
            At::Dart => false,
            At::Crease => n == 2,
            At::Corner => n == 1,
        }
    }

    /// The point within a patch nearest one of its corners.
    fn inner(&self, f: usize, k: usize) -> V3 {
        let q = self.quad(f);
        let m = self.sector(f, q[k]) as f64;
        let n = match self.at(q[k]) {
            At::Smooth | At::Dart => m,
            At::Crease => 2.0 * m,
            At::Corner => 4.0 * m,
        };
        mean(&[
            (n, self.p(q[k])),
            (2.0, self.p(q[(k + 1) % 4])),
            (2.0, self.p(q[(k + 3) % 4])),
            (1.0, self.p(q[(k + 2) % 4])),
        ])
    }

    /// The point on the edge from `v` to `w`, nearest `v`.
    fn edge(&self, v: u32, w: u32) -> V3 {
        if self.sharp(v, w) {
            return mean(&[(2.0, self.p(v)), (1.0, self.p(w))]);
        }
        let own = self.sides[&key(v, w)].iter().map(|&f| {
            let k = self.quad(f).iter().position(|x| *x == v).unwrap();
            (1.0, self.inner(f, k))
        });
        mean(&own.collect::<Vec<_>>())
    }

    /// Where a vertex ends up on the surface.
    fn corner(&self, v: u32) -> V3 {
        match self.at(v) {
            At::Corner => self.p(v),
            At::Crease => {
                let c = self.creases(v);
                mean(&[(1.0, self.p(c[0])), (4.0, self.p(v)), (1.0, self.p(c[1]))])
            }
            At::Smooth | At::Dart => {
                let all = self.quads[v as usize].iter();
                mean(
                    &all.map(|&(f, k)| (1.0, self.inner(f, k)))
                        .collect::<Vec<_>>(),
                )
            }
        }
    }

    /// The patch of a quad, u going along its first edge and v against its
    /// last.
    fn patch(&self, f: usize) -> Bezier {
        let q = self.quad(f);
        let mut b = [[[0.0; 3]; 4]; 4];
        // The corners' places in it, and the ways to the next and the last.
        let at: [([usize; 2], [i32; 2], [i32; 2]); 4] = [
            ([0, 0], [1, 0], [0, 1]),
            ([3, 0], [0, 1], [-1, 0]),
            ([3, 3], [-1, 0], [0, -1]),
            ([0, 3], [0, -1], [1, 0]),
        ];
        for (k, (c, next, last)) in at.into_iter().enumerate() {
            let go = |d: [i32; 2]| [0, 1].map(|i| (c[i] as i32 + d[i]) as usize);
            let (n, l) = (go(next), go(last));
            let i = go([next[0] + last[0], next[1] + last[1]]);
            b[c[0]][c[1]] = self.corner(q[k]);
            b[n[0]][n[1]] = self.edge(q[k], q[(k + 1) % 4]);
            b[l[0]][l[1]] = self.edge(q[k], q[(k + 3) % 4]);
            b[i[0]][i[1]] = self.inner(f, k);
        }
        b
    }
}

/// The middle two splits of a row of four, from `a` to `b` along it.
fn part(mut p: [V3; 4], a: f64, b: f64) -> [V3; 4] {
    // Up to b, and what is left of that from a.
    let cut = |p: [V3; 4], t: f64| -> ([V3; 4], [V3; 4]) {
        let q = [0, 1, 2].map(|i| lerp(p[i], p[i + 1], t));
        let r = [0, 1].map(|i| lerp(q[i], q[i + 1], t));
        let s = lerp(r[0], r[1], t);
        ([p[0], q[0], r[0], s], [s, r[1], q[2], p[3]])
    };
    if b < 1.0 {
        p = cut(p, b).0;
    }
    if a > 0.0 {
        p = cut(p, a / b).1;
    }
    p
}

fn part2(b: &Bezier, u: [f64; 2], v: [f64; 2]) -> Bezier {
    let rows = b.map(|r| part(r, v[0], v[1]));
    let mut out = [[[0.0; 3]; 4]; 4];
    for j in 0..4 {
        let c = part([rows[0][j], rows[1][j], rows[2][j], rows[3][j]], u[0], u[1]);
        (0..4).for_each(|i| out[i][j] = c[i]);
    }
    out
}

/// A face of the first cage, as far as it has been taken apart.
struct Root {
    /// What is done: where in the face, and the patch there.
    done: Vec<(Box2, Bezier)>,
    net: Net,
    /// What is not yet: quads of `net`, and where the corners of each are.
    open: Vec<(usize, [[f64; 2]; 4])>,
    /// Those, with what they look like now.
    rough: Vec<(Box2, Bezier)>,
}

const SQUARE: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

fn box_of(at: &[[f64; 2]; 4]) -> Box2 {
    [0, 1].map(|k| {
        let (lo, hi) = at
            .iter()
            .fold((1.0f64, 0.0f64), |m, p| (m.0.min(p[k]), m.1.max(p[k])));
        [lo, hi]
    })
}

/// A patch turned so that its u and v are the face's.
fn turned(b: Bezier, at: &[[f64; 2]; 4]) -> Bezier {
    let bx = box_of(at);
    let low = |k: usize, c: usize| at[c][k] == bx[k][0];
    let mut out = b;
    for i in 0..4 {
        for j in 0..4 {
            // Its own first corner and ways, in the face's.
            let (along_u, c0) = (at[0][1] == at[1][1], 0);
            let (mut u, mut v) = if along_u { (i, j) } else { (j, i) };
            if !low(0, c0) {
                u = 3 - u;
            }
            if !low(1, c0) {
                v = 3 - v;
            }
            out[u][v] = b[i][j];
        }
    }
    out
}

impl Root {
    /// The part of a net round some of its quads.
    fn cropped(net: &Net, keep: &[(usize, [[f64; 2]; 4])]) -> (Net, Vec<(usize, [[f64; 2]; 4])>) {
        let quads = net.cage.indices.as_chunks::<4>().0;
        let mut near = vec![false; net.cage.positions.len()];
        for (f, _) in keep {
            quads[*f].iter().for_each(|&v| near[v as usize] = true);
        }
        let mut name = vec![u32::MAX; near.len()];
        let mut out = Net {
            cage: Cage::default(),
            edges: HashMap::new(),
            vertices: Vec::new(),
        };
        let mut open = Vec::new();
        for (f, q) in quads.iter().enumerate() {
            if !q.iter().any(|&v| near[v as usize]) {
                continue;
            }
            if let Some((_, at)) = keep.iter().find(|k| k.0 == f) {
                open.push((out.cage.counts.len(), *at));
            }
            out.cage.counts.push(4);
            for &v in q {
                let n = &mut name[v as usize];
                if *n == u32::MAX {
                    *n = out.cage.positions.len() as u32;
                    out.cage.positions.push(net.cage.positions[v as usize]);
                    out.vertices.push(net.vertices[v as usize]);
                }
                out.cage.indices.push(*n);
            }
        }
        for (&(a, b), &s) in &net.edges {
            let (a, b) = (name[a as usize], name[b as usize]);
            if a != u32::MAX && b != u32::MAX {
                out.edges.insert(key(a, b), s);
            }
        }
        (out, open)
    }

    /// Puts what is a B-spline by now with what is done.
    fn settle(&mut self, options: &SubdivisionOptions) {
        let round = Around::new(&self.net, options.sharp_boundary);
        self.rough.clear();
        let mut open = Vec::new();
        for (f, at) in std::mem::take(&mut self.open) {
            let fine = round.quad(f).iter().all(|&v| round.regular(f, v));
            let one = (box_of(&at), turned(round.patch(f), &at));
            if fine {
                self.done.push(one);
            } else {
                open.push((f, at));
                self.rough.push(one);
            }
        }
        self.open = open;
    }

    /// One level on. Gives how far what was rough is off now.
    fn split(&mut self, options: &SubdivisionOptions) -> Option<f64> {
        let (cage, origins, edges, vertices) =
            once(&self.net.cage, &self.net.edges, &self.net.vertices, options)?;
        let net = Net {
            cage,
            edges,
            vertices,
        };
        let mut keep = Vec::new();
        for (child, (_, o)) in origins.iter().enumerate() {
            if let Some((_, at)) = self.open.iter().find(|f| f.0 == o.face) {
                let half = |a: usize, b: usize| [0, 1].map(|k| 0.5 * (at[a][k] + at[b][k]));
                let c = o.corner;
                keep.push((
                    child,
                    [
                        at[c],
                        half(c, (c + 1) % 4),
                        half(0, 2),
                        half((c + 3) % 4, c),
                    ],
                ));
            }
        }
        let round = Around::new(&net, options.sharp_boundary);
        let mut off = 0.0f64;
        for (f, at) in &keep {
            let q = round.quad(*f);
            let bx = box_of(at);
            let holds = |r: &&(Box2, Bezier)| {
                (0..2).all(|k| r.0[k][0] <= bx[k][0] && r.0[k][1] >= bx[k][1])
            };
            let (b, patch) = self.rough.iter().find(holds)?;
            for k in 0..4 {
                let t = [0, 1].map(|i| (at[k][i] - b[i][0]) / (b[i][1] - b[i][0]));
                let row = patch.map(|r| part(r, 0.0, t[1].max(1e-300))[3]);
                let p = part(row, 0.0, t[0].max(1e-300))[3];
                off = off.max(super::v3::dist(p, round.corner(q[k])));
            }
        }
        drop(round);
        (self.net, self.open) = Root::cropped(&net, &keep);
        self.settle(options);
        Some(off)
    }

    fn surface(&self) -> Option<NurbsSurface> {
        let all = || self.done.iter().chain(&self.rough);
        let stops = [0, 1].map(|k| {
            let mut s: Vec<f64> = all().flat_map(|p| p.0[k]).collect();
            s.sort_by(f64::total_cmp);
            s.dedup();
            s
        });
        let n = [0, 1].map(|k| 3 * (stops[k].len() - 1) + 1);
        let mut control = vec![[0.0; 3]; n[0] * n[1]];
        for (i, u) in stops[0].windows(2).enumerate() {
            for (j, v) in stops[1].windows(2).enumerate() {
                let (b, patch) = all().find(|p| {
                    p.0[0][0] <= u[0] && p.0[0][1] >= u[1] && p.0[1][0] <= v[0] && p.0[1][1] >= v[1]
                })?;
                let t =
                    |k: usize, w: &[f64]| [w[0], w[1]].map(|x| (x - b[k][0]) / (b[k][1] - b[k][0]));
                let own = part2(patch, t(0, u), t(1, v));
                for (a, row) in own.iter().enumerate() {
                    for (c, p) in row.iter().enumerate() {
                        control[(3 * i + a) * n[1] + 3 * j + c] = *p;
                    }
                }
            }
        }
        let knots = |s: &[f64]| {
            let mut k = vec![s[0]];
            s.iter().for_each(|t| k.extend([*t; 3]));
            k.push(s[s.len() - 1]);
            k
        };
        let (ku, kv) = (knots(&stops[0]), knots(&stops[1]));
        NurbsSurface::new(3, 3, ku, kv, n[0], n[1], &control, None).ok()
    }
}

/// The Catmull-Clark surface of a cage as NURBS surfaces, within `tolerance`
/// of it: one for each of its quads, and as many as it has sides for each
/// other face.
///
/// Creases and corners stay sharp, and ones that are sharp for some levels
/// only turn smooth as they do in the surface, which takes more patches. Two
/// surfaces at one edge of the cage have the same edge. Each one's normal
/// points the way its face does. With `brep-kernel`, `brep::sew` makes a solid
/// of a closed cage's.
///
/// ```
/// use threers::geometries::subdivision::{Cage, SubdivisionOptions};
/// use threers::nurbs::from_subdivision;
///
/// let cube = Cage {
///     positions: (0..8).map(|i| [i & 1, i >> 1 & 1, i >> 2].map(|b| b as f32 * 2.0 - 1.0)).collect(),
///     counts: vec![4; 6],
///     indices: vec![0, 2, 3, 1, 4, 5, 7, 6, 0, 1, 5, 4, 2, 6, 7, 3, 0, 4, 6, 2, 1, 3, 7, 5],
/// };
/// let all = from_subdivision(&cube, &SubdivisionOptions::default(), 1e-4)?;
/// assert_eq!(all.len(), 6);
/// // Where the corner of the cube went.
/// let p = all[0].point(0.0, 0.0);
/// assert!((p[0] + 0.5).abs() < 1e-6);
/// # Ok::<(), threers::nurbs::SubdError>(())
/// ```
pub fn from_subdivision(
    cage: &Cage,
    options: &SubdivisionOptions,
    tolerance: f64,
) -> Result<Vec<NurbsSurface>, SubdError> {
    if !(tolerance > 0.0) {
        return fail("the tolerance is no size");
    }
    let n = cage.positions.len() as u32;
    let whole = cage.counts.iter().map(|&c| c as usize).sum::<usize>() == cage.indices.len();
    if !whole || cage.indices.iter().any(|&v| v >= n) || cage.counts.is_empty() {
        return fail("the cage's faces do not fit its vertices");
    }
    if cage.positions.iter().flatten().any(|c| !c.is_finite()) {
        return fail("the cage has a place that is no number");
    }
    let mut at = 0;
    for (f, &c) in cage.counts.iter().enumerate() {
        let own = &cage.indices[at..at + c as usize];
        at += c as usize;
        if c < 3 || (0..own.len()).any(|i| own[i + 1..].contains(&own[i])) {
            return fail(format!("face {f} of the cage is no polygon"));
        }
    }
    let (edges, vertices) = sharpnesses(cage.positions.len(), options);
    let mut net = Net {
        cage: cage.clone(),
        edges,
        vertices,
    };
    // Until there are quads only, and each crease is one for good or none.
    let fading = |net: &Net| {
        let mut all = net.edges.values().chain(&net.vertices);
        all.any(|s| *s > 0.0 && sharpness(*s).is_finite())
    };
    while net.cage.counts.iter().any(|c| *c != 4) || fading(&net) {
        let Some((cage, _, edges, vertices)) = once(&net.cage, &net.edges, &net.vertices, options)
        else {
            return fail("the cage has no faces");
        };
        if cage.counts.len() > 1_000_000 {
            return fail("creases that are sharp for so many levels make too many patches");
        }
        net = Net {
            cage,
            edges,
            vertices,
        };
    }
    let mut roots: Vec<Root> = {
        let round = Around::new(&net, options.sharp_boundary);
        (0..net.cage.counts.len())
            .map(|f| {
                let fine = round.quad(f).iter().all(|&v| round.regular(f, v));
                let mut r = Root {
                    done: Vec::new(),
                    net: Net {
                        cage: Cage::default(),
                        edges: HashMap::new(),
                        vertices: Vec::new(),
                    },
                    open: Vec::new(),
                    rough: Vec::new(),
                };
                let whole = (box_of(&SQUARE), round.patch(f));
                if fine {
                    r.done.push(whole);
                } else {
                    (r.net, r.open) = Root::cropped(&net, &[(f, SQUARE)]);
                    r.rough.push(whole);
                }
                r
            })
            .collect()
    };
    // All to one depth: two beside each other are to have one edge.
    let mut off = 0.0;
    for _ in 0..=16 {
        off = 0.0f64;
        let before: Vec<NurbsSurface> = (roots.iter().map(Root::surface).collect::<Option<_>>())
            .ok_or_else(|| SubdError("the patches do not fit together".into()))?;
        for r in roots.iter_mut().filter(|r| !r.open.is_empty()) {
            let by = r.split(options);
            off = off.max(by.ok_or_else(|| SubdError("a face came to nothing".into()))?);
        }
        // Between the places looked at it can be a little more.
        if 2.0 * off <= tolerance {
            return Ok(before);
        }
    }
    fail(format!("the surface is still {off} off"))
}

#[cfg(test)]
mod tests {
    use super::super::v3;
    use super::*;
    use crate::geometries::subdivision::catmull_clark;

    fn cube() -> Cage {
        Cage {
            positions: (0..8u32)
                .map(|i| [i & 1, i >> 1 & 1, i >> 2].map(|b| b as f32 * 2.0 - 1.0))
                .collect(),
            counts: vec![4; 6],
            indices: vec![
                0, 2, 3, 1, 4, 5, 7, 6, 0, 1, 5, 4, 2, 6, 7, 3, 0, 4, 6, 2, 1, 3, 7, 5,
            ],
        }
    }

    /// The furthest any vertex of a fine subdivision is from the surfaces.
    fn off(cage: &Cage, o: &SubdivisionOptions, all: &[NurbsSurface]) -> f64 {
        let fine = catmull_clark(cage.clone(), 5, o);
        let n = 64;
        let grid: Vec<V3> = (all.iter())
            .flat_map(|s| {
                (0..=n * n + 2 * n).map(move |i| {
                    let (u, v) = (i / (n + 1), i % (n + 1));
                    s.point(u as f64 / n as f64, v as f64 / n as f64)
                })
            })
            .collect();
        (fine.positions.iter().step_by(7))
            .map(|p| {
                let p = p.map(f64::from);
                grid.iter()
                    .map(|q| v3::dist(p, *q))
                    .fold(f64::MAX, f64::min)
            })
            .fold(0.0, f64::max)
    }

    /// The furthest two surfaces are apart at an edge they share, where each
    /// has another.
    fn gaps(all: &[NurbsSurface]) -> (usize, f64) {
        let side = |s: &NurbsSurface, k: usize, t: f64| match k {
            0 => s.point(t, 0.0),
            1 => s.point(1.0, t),
            2 => s.point(1.0 - t, 1.0),
            _ => s.point(0.0, 1.0 - t),
        };
        let (mut lone, mut most) = (0, 0.0f64);
        for (i, a) in all.iter().enumerate() {
            for k in 0..4 {
                let mut best = f64::MAX;
                for (j, b) in all.iter().enumerate() {
                    for l in (0..4).filter(|l| (i, k) != (j, *l)) {
                        for back in [false, true] {
                            let d = (0..=8)
                                .map(|t| {
                                    let t = t as f64 / 8.0;
                                    let u = if back { 1.0 - t } else { t };
                                    v3::dist(side(a, k, t), side(b, l, u))
                                })
                                .fold(0.0, f64::max);
                            best = best.min(d);
                        }
                    }
                }
                if best > 1e-3 {
                    lone += 1;
                } else {
                    most = most.max(best);
                }
            }
        }
        (lone, most)
    }

    #[test]
    fn a_cube_is_six_patches_without_gaps() {
        let o = SubdivisionOptions::default();
        for tolerance in [1e-2, 1e-4] {
            let all = from_subdivision(&cube(), &o, tolerance).unwrap();
            assert_eq!(all.len(), 6);
            let (lone, gap) = gaps(&all);
            assert!(lone == 0 && gap < 1e-6, "{lone} {gap}");
            assert!(off(&cube(), &o, &all) < 0.012);
            // Outwards.
            for s in &all {
                let n = s.normal(0.5, 0.5).unwrap();
                assert!(v3::dot(n, s.point(0.5, 0.5)) > 0.0);
            }
        }
        let fine = from_subdivision(&cube(), &o, 1e-5).unwrap();
        assert!(fine[0].n_u() > 7 && fine[0].n_u() < 80, "{}", fine[0].n_u());
    }

    #[test]
    fn a_regular_sheet_is_exact() {
        // A bumpy grid: a uniform B-spline, and its border by itself.
        let n = 5u32;
        let cage = Cage {
            positions: (0..n * n)
                .map(|i| [(i % n) as f32, (i / n) as f32, ((i * 7) % 5) as f32 * 0.3])
                .collect(),
            counts: vec![4; 16],
            indices: (0..16)
                .flat_map(|f| {
                    let a = f / 4 * n + f % 4;
                    [a, a + 1, a + n + 1, a + n]
                })
                .collect(),
        };
        let o = SubdivisionOptions {
            sharp_boundary: true,
            ..Default::default()
        };
        let all = from_subdivision(&cage, &o, 1e-3).unwrap();
        assert!(all.iter().all(|s| s.n_u() == 4 && s.n_v() == 4));
        let (lone, gap) = gaps(&all);
        assert!(lone == 16 && gap < 1e-6, "{lone} {gap}");
        assert_eq!(all[0].point(0.0, 0.0), cage.positions[0].map(f64::from));
        assert!(off(&cage, &o, &all) < 0.02);
    }

    #[test]
    fn creases_and_odd_faces_hold() {
        let mut o = SubdivisionOptions::default();
        // The bottom's edges for good, and one of the top's for a while.
        o.creases = vec![(0, 1), (1, 3), (3, 2), (2, 0)];
        o.edge_sharpness = vec![(4, 5, 1.5)];
        let all = from_subdivision(&cube(), &o, 1e-3).unwrap();
        assert_eq!(all.len(), 96);
        let (lone, gap) = gaps(&all);
        assert!(lone == 0 && gap < 1e-6, "{lone} {gap}");
        assert!(off(&cube(), &o, &all) < 0.012);
        // A tetrahedron, whose faces have three sides.
        let tet = Cage {
            positions: vec![
                [1.0, 1.0, 1.0],
                [-1.0, -1.0, 1.0],
                [-1.0, 1.0, -1.0],
                [1.0, -1.0, -1.0],
            ],
            counts: vec![3; 4],
            indices: vec![0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3],
        };
        let o = SubdivisionOptions::default();
        let all = from_subdivision(&tet, &o, 1e-3).unwrap();
        assert_eq!(all.len(), 12);
        assert!(gaps(&all).0 == 0 && off(&tet, &o, &all) < 0.02);
        let bad = Cage {
            counts: vec![2],
            indices: vec![0, 1],
            ..tet
        };
        assert!(from_subdivision(&bad, &o, 1e-3).is_err());
    }
}
