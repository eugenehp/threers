//! Sheets sewn along their edges, into solids where they close.
//!
//! A spline surface is a sheet by itself, [`Body::sheet`], and a solid with a
//! face taken off is one too, [`Body::without`]. [`sew`] finds which open
//! edges of any number of them run along each other and gives each two that do
//! one edge between them, so that what comes out is watertight because its
//! faces share their edges, as with any other [`Body`].

use super::body::{closes, Edge, Face, TrimLoop};
use super::{Body, Surface};
use crate::nurbs::{v3, NurbsCurve, NurbsSurface, V3};
use std::collections::HashMap;

/// How to [`sew`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SewOptions {
    /// How far apart two edges may be and still be one. The edge goes halfway
    /// between them.
    pub gap: f64,
    /// Closes the flat openings left with flat faces.
    pub cap: bool,
}

impl SewOptions {
    pub fn within(gap: f64) -> SewOptions {
        SewOptions { gap, cap: false }
    }

    /// With flat openings closed.
    pub fn capped(mut self) -> SewOptions {
        self.cap = true;
        self
    }
}

/// What [`sew`] made.
#[derive(Debug, Clone)]
pub struct Sewn {
    pub body: Body,
    /// The edges of it that have one face only. None: it is closed.
    pub open: Vec<usize>,
    /// The furthest apart that anything was that is joined now.
    pub gap: f64,
}

impl Sewn {
    pub fn is_solid(&self) -> bool {
        self.open.is_empty()
    }

    /// The solid, or why it is none.
    pub fn solid(self) -> Result<Body, SewError> {
        match self.open.first() {
            None => Ok(self.body),
            Some(&e) => Err(SewError::Open {
                edges: self.open.len(),
                at: self.body.vertices()[self.body.edges()[e].vertices[0]],
            }),
        }
    }
}

/// Why sheets could not be sewn, or are no solid.
#[derive(Debug, Clone, PartialEq)]
pub enum SewError {
    Empty,
    /// The gap allowed, or a tolerance, is no size.
    Size(f64),
    /// More than two edges run along each other here.
    Crowded(V3),
    /// The faces cannot all face outwards: the way round comes back on the
    /// other side, as on a Möbius strip.
    OneSided,
    /// A face whose outline cannot be filled.
    Face(usize),
    /// So many edges have one face only, one of them here.
    Open {
        edges: usize,
        at: V3,
    },
    /// An outline is this far off its surface.
    Off(f64),
    /// An outline that does not come back to its start, or not by the way it
    /// went on a surface that closes on itself.
    Outline(usize),
}

impl std::fmt::Display for SewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SewError::Empty => write!(f, "there is nothing to sew"),
            SewError::Size(s) => write!(f, "a gap or a tolerance cannot be {s}"),
            SewError::Crowded(p) => {
                write!(f, "more than two edges run along each other at {p:?}")
            }
            SewError::OneSided => write!(f, "the faces have no inside and outside"),
            SewError::Face(i) => write!(f, "face {i} cannot be filled"),
            SewError::Open { edges, at } => {
                write!(f, "{edges} edges are open, one of them at {at:?}")
            }
            SewError::Off(by) => write!(f, "an outline is {by} off its surface"),
            SewError::Outline(i) => write!(f, "outline {i} is no ring on its surface"),
        }
    }
}
impl std::error::Error for SewError {}

impl Body {
    /// A whole spline surface as a body of one face, its sides as edges that
    /// follow it within `tolerance`. Where it closes on itself, as a tube
    /// does, it is closed.
    pub fn sheet(surface: &NurbsSurface, tolerance: f64) -> Body {
        let (du, dv) = (surface.domain_u(), surface.domain_v());
        let s = Surface::nurbs(surface.clone());
        let [round_u, round_v] = closes(&s).map(|c| c.is_some());
        // Its corners, going round.
        let uv = [[du.0, dv.0], [du.1, dv.0], [du.1, dv.1], [du.0, dv.1]];
        let mut vertices: Vec<V3> = Vec::new();
        let corners = uv.map(|p| {
            let p = surface.point(p[0], p[1]);
            let same = |q: &V3| v3::dist(*q, p) <= 1e-9 * (1.0 + v3::norm(p));
            vertices.iter().position(same).unwrap_or_else(|| {
                vertices.push(p);
                vertices.len() - 1
            })
        });
        let mut edges: Vec<Edge> = Vec::new();
        let mut own: Vec<usize> = Vec::new();
        let mut ring: (Vec<usize>, Vec<[f64; 2]>) = Default::default();
        // Each side's edge and its parameters along the side, going up.
        let mut sides: [Option<(usize, Vec<f64>)>; 4] = [None, None, None, None];
        for k in 0..4 {
            let (from, to) = (uv[k], uv[(k + 1) % 4]);
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            // The parameter that changes along it.
            let along = k % 2;
            let (d, breaks) = if along == 0 {
                (du, surface.breakpoints_u())
            } else {
                (dv, surface.breakpoints_v())
            };
            let at = |t: f64| {
                let mut p = from;
                p[along] = t;
                surface.point(p[0], p[1])
            };
            let size = (0..=8)
                .map(|i| v3::dist(at(d.0 + (d.1 - d.0) * i as f64 / 8.0), vertices[a]))
                .fold(0.0, f64::max);
            if a == b && size <= 1e-9 * (1.0 + v3::norm(vertices[a])) {
                // One point all the way.
                for p in [from, to] {
                    ring.0.push(a);
                    ring.1.push(p);
                }
                continue;
            }
            let twin = [k >= 2 && round_v, k >= 2 && round_u][along];
            let found = if twin { sides[k - 2].clone() } else { None };
            let up = from[along] < to[along];
            let (edge, t) = found.unwrap_or_else(|| {
                let t = divided(&at, d, &breaks, tolerance, a == b);
                let (first, last) = if up { (a, b) } else { (b, a) };
                let mut run = vec![first];
                for &t in &t[1..t.len() - 1] {
                    run.push(vertices.len());
                    vertices.push(at(t));
                }
                run.push(last);
                edges.push(Edge {
                    surfaces: (0, 0),
                    vertices: run,
                    closed: first == last,
                });
                (edges.len() - 1, t)
            });
            own.push(edge);
            let run = edges[edge].vertices.iter().zip(&t);
            let mut run: Vec<(usize, [f64; 2])> = run
                .map(|(&v, &t)| {
                    let mut p = from;
                    p[along] = t;
                    (v, p)
                })
                .collect();
            if !up {
                run.reverse();
            }
            ring.0.extend(run.iter().map(|r| r.0));
            ring.1.extend(run.iter().map(|r| r.1));
            sides[k] = Some((edge, t));
        }
        let face = Face {
            surface: 0,
            edges: own,
            flipped: false,
            u_range: du,
            v_range: dv,
            u_wraps: false,
            v_wraps: false,
            loops: Some(vec![outline(ring.0, ring.1)]),
        };
        Body::from_parts(vec![s], vertices, edges, vec![face])
    }

    /// A piece of a surface as a body of one face, inside the largest of
    /// `outlines` and outside the others. Each is curves on the surface, head
    /// to tail; they may be up to `tolerance` off it, and are followed within
    /// that.
    pub fn trimmed_sheet(
        surface: Surface,
        outlines: &[Vec<NurbsCurve>],
        tolerance: f64,
    ) -> Result<Body, SewError> {
        if !(tolerance > 0.0 && tolerance.is_finite()) {
            return Err(SewError::Size(tolerance));
        }
        let (mut vertices, mut edges, mut loops) = (Vec::new(), Vec::new(), Vec::new());
        for (which, curves) in outlines.iter().enumerate() {
            let bad = SewError::Outline(which);
            let end = |c: &NurbsCurve, k: f64| c.point(c.param_at(k));
            let n = curves.len();
            for i in 0..n {
                let (p, q) = (end(&curves[i], 1.0), end(&curves[(i + 1) % n], 0.0));
                if v3::dist(p, q) > tolerance {
                    return Err(bad);
                }
            }
            let first = vertices.len();
            vertices.extend(curves.iter().map(|c| end(c, 0.0)));
            let mut ring: Vec<usize> = Vec::new();
            for (i, c) in curves.iter().enumerate() {
                let at = |t: f64| c.point(t);
                let t = divided(&at, c.domain(), &c.breakpoints(), tolerance, n == 1);
                let mut run = vec![first + i];
                for &t in &t[1..t.len() - 1] {
                    run.push(vertices.len());
                    vertices.push(at(t));
                }
                ring.extend(&run);
                run.push(first + (i + 1) % n);
                edges.push(Edge {
                    surfaces: (0, 0),
                    vertices: run,
                    closed: n == 1,
                });
            }
            let mut uv: Vec<[f64; 2]> = Vec::with_capacity(ring.len());
            // At a pole it goes from where it came up to where it goes down.
            let mut round: Vec<usize> = Vec::with_capacity(ring.len());
            let mut poles: Vec<usize> = Vec::new();
            for &v in &ring {
                let p = vertices[v];
                let off = surface.distance(p);
                if off > tolerance {
                    return Err(SewError::Off(off));
                }
                let pole = poles_of(&surface).any(|q| v3::dist(p, q) <= 1e-2 * tolerance);
                let after = poles.last() == Some(&uv.len()) && !uv.is_empty();
                let last = uv.last().map(|q: &[f64; 2]| (q[0], q[1]));
                let last = last.filter(|q| !q.0.is_nan());
                let at = match last {
                    Some(near) if surface.period() == (None, None) => {
                        let at = surface.invert_beside(p, near);
                        at.map(|at| surface.seam_near(p, at, near))
                    }
                    Some(near) => surface.invert_near(p, near),
                    None => surface.invert(p),
                };
                let (u, v_at) = at.ok_or(bad.clone())?;
                if pole {
                    let u = last.map_or(f64::NAN, |l| l.0);
                    round.extend([v, v]);
                    uv.extend([[u, v_at]; 2]);
                    poles.push(uv.len());
                } else {
                    if after {
                        let n = uv.len();
                        uv[n - 1][0] = u;
                    }
                    round.push(v);
                    uv.push([u, v_at]);
                }
            }
            if !poles.is_empty() {
                at_poles(&mut uv, &poles, surface.period().0);
                // In steps less than half way round, or it is taken for one
                // over the seam.
                for &at in poles.iter().rev() {
                    let (p, q, v) = (uv[at - 2], uv[at - 1], round[at - 1]);
                    let part = |k: f64| [p[0] + (q[0] - p[0]) * k / 3.0, p[1]];
                    uv.splice(at - 1..at - 1, [part(1.0), part(2.0)]);
                    round.splice(at - 1..at - 1, [v, v]);
                }
            }
            let ring = round;
            let l = outline(ring, uv);
            if l.is_degenerate()
                || l.wraps(surface.closure()).contains(&true)
                || leaps(&l, &surface)
            {
                return Err(bad);
            }
            loops.push(l);
        }
        loops.sort_by(|a, b| b.area.abs().total_cmp(&a.area.abs()));
        let Some(outer) = loops.first() else {
            return Err(SewError::Empty);
        };
        let (u, v) = range(&outer.uv);
        for (i, l) in loops.iter_mut().enumerate() {
            if (l.area > 0.0) != (i == 0) {
                turn_round(l);
            }
        }
        let face = Face {
            surface: 0,
            edges: (0..edges.len()).collect(),
            flipped: false,
            u_range: u,
            v_range: v,
            u_wraps: false,
            v_wraps: false,
            loops: Some(loops),
        };
        Ok(Body::from_parts(vec![surface], vertices, edges, vec![face]))
    }

    /// The same without some of its faces, open where they were.
    pub fn without(&self, faces: &[usize]) -> Body {
        let mut w = Work::default();
        w.take(self);
        let all = std::mem::take(&mut w.faces).into_iter().enumerate();
        w.faces = all
            .filter(|(i, _)| !faces.contains(i))
            .map(|f| f.1)
            .collect();
        w.body()
    }
}

/// Where all of a round surface's u are one place.
pub(super) fn poles_of(s: &Surface) -> impl Iterator<Item = V3> {
    let both = match s {
        Surface::Cone { apex, .. } => [Some(*apex), None],
        Surface::Sphere {
            center,
            axis,
            radius,
            ..
        } => [1.0, -1.0].map(|k| Some(v3::add(*center, v3::scale(*axis, k * radius)))),
        _ => [None; 2],
    };
    both.into_iter().flatten()
}

/// Parameters of a loop that goes over poles, where u can be anything, made to
/// come back to where they start. `poles` are the places after each.
fn at_poles(uv: &mut [[f64; 2]], poles: &[usize], period: Option<f64>) {
    let n = uv.len();
    // One that starts at a pole comes back to it in the end.
    if uv[0][0].is_nan() {
        let u = uv[n - 1][0];
        uv[0][0] = u;
        if uv[1][0].is_nan() {
            uv[1][0] = u;
        }
    }
    if poles[poles.len() - 1] == n {
        uv[n - 1][0] = uv[0][0];
    }
    let Some(t) = period else { return };
    // What is left over in the end is made up at the first pole.
    let first = poles[0] - 1;
    let turns = ((uv[n - 1][0] - uv[0][0]) / t).round();
    if poles[0] > 2 {
        uv[first..].iter_mut().for_each(|p| p[0] -= t * turns);
    }
    let area: f64 = (0..n)
        .map(|i| uv[i][0] * uv[(i + 1) % n][1] - uv[i][1] * uv[(i + 1) % n][0])
        .sum();
    let (u, v) = range(uv);
    if area.abs() <= 1e-9 * (u.1 - u.0).max(t) * (v.1 - v.0) {
        // Up and down in one place: all the way round between.
        let to = poles.get(1).map_or(n, |p| p - 1);
        uv[first..to].iter_mut().for_each(|p| p[0] += t);
    }
}

/// A closed row of parameters as a loop.
pub(crate) fn outline(vertices: Vec<usize>, uv: Vec<[f64; 2]>) -> TrimLoop {
    let (u, v) = range(&uv);
    let size = [u.1 - u.0, v.1 - v.0];
    let same = |p: [f64; 2], q: [f64; 2]| (0..2).all(|k| (p[k] - q[k]).abs() <= 1e-9 * size[k]);
    let mut out = TrimLoop {
        vertices: Vec::new(),
        uv: Vec::new(),
        area: 0.0,
    };
    for (v, p) in vertices.into_iter().zip(uv) {
        let last = out.vertices.last().zip(out.uv.last());
        if last.is_none_or(|(w, q)| *w != v || !same(p, *q)) {
            out.vertices.push(v);
            out.uv.push(p);
        }
    }
    while let ([a, .., b], [p, .., q]) = (&out.vertices[..], &out.uv[..]) {
        if a != b || !same(*p, *q) {
            break;
        }
        out.vertices.pop();
        out.uv.pop();
    }
    out.area = area(&out.uv);
    out
}

fn area(uv: &[[f64; 2]]) -> f64 {
    let turn = |i: usize| {
        let (a, b) = (uv[i], uv[(i + 1) % uv.len()]);
        a[0] * b[1] - a[1] * b[0]
    };
    (0..uv.len()).map(turn).sum::<f64>() / 2.0
}

pub(super) fn turn_round(l: &mut TrimLoop) {
    l.vertices.reverse();
    l.uv.reverse();
    l.area = -l.area;
}

fn range(uv: &[[f64; 2]]) -> ((f64, f64), (f64, f64)) {
    let of = |k: usize| {
        let all = uv.iter().map(|p| p[k]);
        all.fold((f64::MAX, f64::MIN), |r, x| (r.0.min(x), r.1.max(x)))
    };
    (of(0), of(1))
}

/// Whether a loop goes from one end of a surface that closes to the other in
/// one step: over its seam.
fn leaps(l: &TrimLoop, s: &Surface) -> bool {
    let round = [s.closure().0, s.closure().1];
    let n = l.uv.len();
    (0..n).any(|i| {
        let (p, q) = (l.uv[i], l.uv[(i + 1) % n]);
        (0..2).any(|k| round[k].is_some_and(|t| (p[k] - q[k]).abs() > 0.5 * t))
    })
}

/// Parameters, ends and all, such that chords between them are within
/// `tolerance` of the curve.
pub(crate) fn divided(
    at: &dyn Fn(f64) -> V3,
    domain: (f64, f64),
    breaks: &[f64],
    tolerance: f64,
    closed: bool,
) -> Vec<f64> {
    let size = domain.1 - domain.0;
    let mut cuts = vec![domain.0];
    for &b in breaks {
        if b > cuts[cuts.len() - 1] + 1e-9 * size && b < domain.1 - 1e-9 * size {
            cuts.push(b);
        }
    }
    cuts.push(domain.1);
    let mut out = vec![domain.0];
    for w in cuts.windows(2) {
        let mut todo = vec![(w[0], w[1], 0)];
        while let Some((a, b, depth)) = todo.pop() {
            let (p, q) = (at(a), at(b));
            let flat = [0.25, 0.5, 0.75].iter().all(|t| {
                let m = at(a + (b - a) * t);
                nearest(m, &[p, q]).0 <= tolerance
            });
            if depth < 10 && !(flat && !(closed && depth < 2)) {
                let m = 0.5 * (a + b);
                todo.push((m, b, depth + 1));
                todo.push((a, m, depth + 1));
            } else {
                out.push(b);
            }
        }
    }
    out
}

/// How far a point is from a row of points, the piece it is nearest to, how
/// far along that, and the point there.
fn nearest(p: V3, row: &[V3]) -> (f64, usize, f64, V3) {
    let mut best = (f64::MAX, 0, 0.0, p);
    for (i, w) in row.windows(2).enumerate() {
        let d = v3::sub(w[1], w[0]);
        let l = v3::dot(d, d);
        let t = if l > 0.0 {
            (v3::dot(v3::sub(p, w[0]), d) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = v3::add(w[0], v3::scale(d, t));
        let far = v3::dist(p, q);
        if far < best.0 {
            best = (far, i, t, q);
        }
    }
    best
}

/// About how far the curve is from each piece of a row of points on it, by how
/// it turns at either end.
fn sags(row: &[V3], closed: bool) -> Vec<f64> {
    let n = row.len() - 1;
    let way = |i: usize| v3::normalize(v3::sub(row[i + 1], row[i]));
    let turn = |i: usize, j: usize| match (way(i), way(j)) {
        (Some(a), Some(b)) => {
            let t = v3::norm(v3::cross(a, b)).atan2(v3::dot(a, b));
            // More is a corner, not a bend.
            if t < 1.6 {
                t
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    let piece = |i: usize| {
        let before = match i {
            0 if closed => turn(n - 1, 0),
            0 => 0.0,
            _ => turn(i - 1, i),
        };
        let after = match i + 1 {
            j if j < n => turn(i, j),
            _ if closed => turn(i, 0),
            _ => 0.0,
        };
        before.max(after) * v3::dist(row[i], row[i + 1]) / 4.0
    };
    (0..n).map(piece).collect()
}

/// An open edge with its points.
struct Row {
    points: Vec<V3>,
    sags: Vec<f64>,
}

#[derive(Default)]
struct Work {
    surfaces: Vec<Surface>,
    vertices: Vec<V3>,
    edges: Vec<Edge>,
    faces: Vec<Face>,
}

impl Work {
    fn take(&mut self, b: &Body) {
        let (s, v, e) = (self.surfaces.len(), self.vertices.len(), self.edges.len());
        self.surfaces.extend_from_slice(b.surfaces());
        self.vertices.extend_from_slice(b.vertices());
        self.edges.extend(b.edges().iter().map(|edge| Edge {
            surfaces: (edge.surfaces.0 + s, edge.surfaces.1 + s),
            vertices: edge.vertices.iter().map(|i| i + v).collect(),
            closed: edge.closed,
        }));
        self.faces.extend(b.faces().iter().map(|f| {
            let mut f = f.clone();
            f.surface += s;
            f.edges.iter_mut().for_each(|i| *i += e);
            let vertices = f.loops.iter_mut().flatten().flat_map(|l| &mut l.vertices);
            vertices.for_each(|i| *i += v);
            f
        }));
    }

    /// The faces that use each edge, one that does twice being there twice.
    fn uses(&self) -> Vec<Vec<usize>> {
        let mut out = vec![Vec::new(); self.edges.len()];
        for (f, face) in self.faces.iter().enumerate() {
            face.edges.iter().for_each(|&e| out[e].push(f));
        }
        out
    }

    /// The body, without what nothing uses.
    fn body(mut self) -> Body {
        let uses = self.uses();
        let mut number = vec![usize::MAX; self.vertices.len()];
        let mut vertices = Vec::new();
        let mut keep = |v: &mut usize| {
            if number[*v] == usize::MAX {
                number[*v] = vertices.len();
                vertices.push(self.vertices[*v]);
            }
            *v = number[*v];
        };
        let mut edges = Vec::new();
        let mut edge_number = vec![usize::MAX; self.edges.len()];
        for (i, mut e) in std::mem::take(&mut self.edges).into_iter().enumerate() {
            let Some(&f) = uses[i].first() else { continue };
            let a = self.faces[f].surface;
            let b = uses[i].get(1).map_or(a, |&f| self.faces[f].surface);
            e.surfaces = (a, b);
            e.vertices.iter_mut().for_each(&mut keep);
            edge_number[i] = edges.len();
            edges.push(e);
        }
        for f in &mut self.faces {
            f.edges.iter_mut().for_each(|e| *e = edge_number[*e]);
            let own = f.loops.iter_mut().flatten().flat_map(|l| &mut l.vertices);
            own.for_each(&mut keep);
        }
        // Surfaces last, for the edges name them.
        let mut number = vec![usize::MAX; self.surfaces.len()];
        let mut surfaces = Vec::new();
        for f in &mut self.faces {
            if number[f.surface] == usize::MAX {
                number[f.surface] = surfaces.len();
                surfaces.push(self.surfaces[f.surface].clone());
            }
            f.surface = number[f.surface];
        }
        for e in &mut edges {
            e.surfaces = (number[e.surfaces.0], number[e.surfaces.1]);
        }
        Body::from_parts(surfaces, vertices, edges, self.faces)
    }

    fn row(&self, e: usize) -> Row {
        let e = &self.edges[e];
        let points: Vec<V3> = e.vertices.iter().map(|&v| self.vertices[v]).collect();
        Row {
            sags: sags(&points, e.closed),
            points,
        }
    }

    /// Where along an edge of `face` a point is, if it is on it.
    fn on(&self, p: V3, row: &Row, face: usize, gap: f64) -> Option<(usize, f64)> {
        let (far, i, t, _) = nearest(p, &row.points);
        (far <= gap + row.sags[i]
            && self.surfaces[self.faces[face].surface].distance(p) <= gap * (1.0 + 1e-9))
            .then_some((i, t))
    }

    /// Puts an edge, or edges one after the other, in the place of one.
    fn replace(&mut self, face: usize, old: usize, new: &[usize]) {
        let from = self.edges[old].vertices.clone();
        let mut to: Vec<usize> = Vec::new();
        for &e in new {
            let skip = usize::from(!to.is_empty());
            to.extend(&self.edges[e].vertices[skip..]);
        }
        self.restate(face, &from, &to);
        let edges = &mut self.faces[face].edges;
        if let Some(k) = edges.iter().position(|&e| e == old) {
            edges.splice(k..=k, new.iter().copied());
        }
    }

    /// Has a face's loops go by other vertices along an edge.
    fn restate(&mut self, face: usize, old: &[usize], new: &[usize]) {
        let surface = &self.surfaces[self.faces[face].surface];
        let place = |v: usize| self.vertices[v];
        let Some(loops) = &mut self.faces[face].loops else {
            return;
        };
        for l in loops {
            for backwards in [false, true] {
                let (mut from, mut to) = (old.to_vec(), new.to_vec());
                if backwards {
                    from.reverse();
                    to.reverse();
                }
                let n = l.vertices.len();
                let shut = from[0] == from[from.len() - 1];
                // Alone in its loop, its end is its start.
                let whole = shut && n == from.len() - 1;
                if !whole && n < from.len() {
                    continue;
                }
                let runs = |i: usize| (0..from.len()).all(|k| l.vertices[(i + k) % n] == from[k]);
                let Some(i) = (0..n).find(|&i| runs(i)) else {
                    continue;
                };
                let was: Vec<[f64; 2]> = (0..from.len()).map(|k| l.uv[(i + k) % n]).collect();
                let line: Vec<V3> = from.iter().map(|&v| place(v)).collect();
                // One that starts elsewhere now, on a loop of its own.
                let turned = whole && to[0] != from[0];
                let last = to.len() - 1;
                let uv = to.iter().enumerate().map(|(k, &v)| {
                    if k == 0 && !turned {
                        return was[0];
                    }
                    if k == last && !turned {
                        return was[was.len() - 1];
                    }
                    let (_, i, t, _) = nearest(place(v), &line);
                    let near = [0, 1].map(|k| was[i][k] + (was[i + 1][k] - was[i][k]) * t);
                    beside(surface, place(v), near)
                });
                let mut own: Vec<(usize, [f64; 2])> = to.iter().copied().zip(uv).collect();
                if whole {
                    own.pop();
                } else {
                    own.extend((from.len()..n).map(|k| {
                        let j = (i + k) % n;
                        (l.vertices[j], l.uv[j])
                    }));
                }
                let (vertices, uv) = own.into_iter().unzip();
                *l = outline(vertices, uv);
                return;
            }
        }
    }

    /// Cuts edge `e` of `face` at points on it.
    fn cut(&mut self, e: usize, face: usize, mut at: Vec<(usize, f64, V3)>) -> Vec<usize> {
        at.sort_by(|a, b| {
            (a.0, a.1)
                .partial_cmp(&(b.0, b.1))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let edge = self.edges[e].clone();
        let p = |w: &Work, v: usize| w.vertices[v];
        // Every vertex, those of the cuts marked. Ones right beside a cut
        // make room for it.
        let mut row: Vec<(usize, bool)> = Vec::new();
        let last = edge.vertices.len() - 1;
        let mut next = at.into_iter().peekable();
        for (i, &v) in edge.vertices.iter().enumerate() {
            row.push((v, false));
            while let Some((_, _, q)) = next.next_if(|c| c.0 == i) {
                let long = v3::dist(p(self, v), p(self, edge.vertices[(i + 1).min(last)]));
                let mut found = None;
                for k in [i, (i + 1).min(last)] {
                    if v3::dist(p(self, edge.vertices[k]), q) <= 1e-3 * long {
                        found = Some(k);
                    }
                }
                match found {
                    Some(k) if k == i => {
                        let n = row.len() - 1;
                        row[n].1 = true;
                    }
                    Some(k) => {
                        // Marked when it comes: a cut of its own, right there.
                        let v = edge.vertices[k];
                        row.push((v, true));
                    }
                    None => {
                        self.vertices.push(q);
                        row.push((self.vertices.len() - 1, true));
                    }
                }
            }
        }
        row.dedup_by(|b, a| {
            let same = a.0 == b.0;
            a.1 |= same && b.1;
            same
        });
        if edge.closed {
            // From the first cut round to it again.
            let marked = row[0].1 || row[row.len() - 1].1;
            row.pop();
            row[0].1 = marked;
            let first = row.iter().position(|r| r.1).unwrap_or(0);
            row.rotate_left(first);
            row.push(row[0]);
        }
        let mut pieces: Vec<Vec<usize>> = vec![vec![row[0].0]];
        for (k, r) in row.iter().enumerate().skip(1) {
            let n = pieces.len() - 1;
            pieces[n].push(r.0);
            if r.1 && k + 1 < row.len() {
                pieces.push(vec![r.0]);
            }
        }
        let new: Vec<usize> = pieces
            .into_iter()
            .map(|vertices| {
                self.edges.push(Edge {
                    surfaces: edge.surfaces,
                    closed: vertices[0] == vertices[vertices.len() - 1],
                    vertices,
                });
                self.edges.len() - 1
            })
            .collect();
        self.replace(face, e, &new);
        new
    }

    /// The edges with one face only, and that face.
    fn open(&self) -> Vec<(usize, usize)> {
        let uses = self.uses().into_iter().enumerate();
        uses.filter_map(|(e, f)| match f[..] {
            [f] => Some((e, f)),
            _ => None,
        })
        .collect()
    }

    /// The corners that ends of open edges are.
    fn corners(&self) -> Vec<usize> {
        let open = self.open();
        // Where any edge ends: a ring's start is only where it was begun,
        // unless another edge ends there.
        let mut ends: Vec<usize> = Vec::new();
        for e in self.edges.iter().filter(|e| !e.closed) {
            ends.extend([e.vertices[0], e.vertices[e.vertices.len() - 1]]);
        }
        let mut corners: Vec<usize> = Vec::new();
        for (e, _) in &open {
            let v = &self.edges[*e].vertices;
            let own = [v[0], v[v.len() - 1]].into_iter();
            corners.extend(own.filter(|v| ends.contains(v)));
        }
        corners.sort_unstable();
        corners.dedup();
        corners
    }

    /// Has a ring start at a point of it, for every face it bounds.
    fn begin(&mut self, e: usize, p: V3) -> usize {
        let old = self.edges[e].vertices.clone();
        let row = self.row(e).points;
        let (_, i, ..) = nearest(p, &row);
        let same = |k: &usize| v3::dist(row[*k], p) <= 1e-9 * (1.0 + v3::norm(p));
        let mut ring = old[..old.len() - 1].to_vec();
        let first = [i, i + 1].into_iter().find(same).unwrap_or_else(|| {
            self.vertices.push(p);
            ring.insert(i + 1, self.vertices.len() - 1);
            i + 1
        });
        let n = ring.len();
        ring.rotate_left(first % n);
        ring.push(ring[0]);
        for f in self.uses()[e].clone() {
            self.restate(f, &old, &ring);
        }
        self.edges[e].vertices = ring;
        self.edges[e].vertices[0]
    }

    /// Gives a round face stated by its extent a seam and loops instead, so
    /// that its rims can be in parts. One that cannot have them is left.
    fn seam(&mut self, face: usize) {
        let f = &self.faces[face];
        let s = self.surfaces[f.surface].clone();
        let (true, false, None, Some(turn)) = (f.u_wraps, f.v_wraps, &f.loops, s.period().0) else {
            return;
        };
        let ends = [f.v_range.0, f.v_range.1];
        let mut rims = f.edges.clone();
        if rims.is_empty() || rims.len() > 2 || !rims.iter().all(|&e| self.edges[e].closed) {
            return;
        }
        // From where another seam already comes to one of them.
        let held = |w: &Work, e: usize| w.is_corner(w.edges[e].vertices[0]);
        if rims.len() == 2 && held(self, rims[1]) {
            rims.reverse();
        }
        if rims.len() == 2 && held(self, rims[1]) {
            return;
        }
        let first = self.edges[rims[0]].vertices[0];
        let Some((u, low)) = s.invert(self.vertices[first]) else {
            return;
        };
        let (high, last) = if let Some(&e) = rims.get(1) {
            let Some((_, v)) = s.invert(self.vertices[self.edges[e].vertices[0]]) else {
                return;
            };
            (v, self.begin(e, s.point(u, v)))
        } else {
            // Up to a pole.
            let pole = ends.into_iter().find(|&v| {
                let p = s.point(u, v);
                (v - low).abs() > 1e-9 && v3::dist(p, s.point(u + 0.5 * turn, v)) < 1e-9
            });
            let Some(v) = pole else { return };
            self.vertices.push(s.point(u, v));
            (v, self.vertices.len() - 1)
        };
        let fine = self.row(rims[0]).sags.into_iter().fold(0.0, f64::max);
        let range = (low.min(high), low.max(high));
        let mut t = divided(&|v| s.point(u, v), range, &[], fine.max(1e-9), false);
        if low > high {
            t.reverse();
        }
        let mut up = vec![first];
        for &v in &t[1..t.len() - 1] {
            up.push(self.vertices.len());
            self.vertices.push(s.point(u, v));
        }
        up.push(last);
        // A rim from `u` once round.
        let round = |e: usize| {
            let mut run = self.edges[e].vertices.clone();
            let mut at = u;
            let mut uv = Vec::new();
            for &v in &run {
                let near = (at, low);
                let (a, b) = s.invert_near(self.vertices[v], near).unwrap_or(near);
                at = a;
                uv.push([a, b]);
            }
            if uv[uv.len() - 1][0] < u {
                run.reverse();
                uv.reverse();
                uv.iter_mut().for_each(|p| p[0] += turn);
            }
            (run, uv)
        };
        let (mut ring, mut uv) = round(rims[0]);
        ring.extend(&up);
        uv.extend(t.iter().map(|&v| [u + turn, v]));
        let (run, back) = match rims.get(1) {
            Some(&e) => round(e),
            None => (vec![last, last], vec![[u, high], [u + turn, high]]),
        };
        ring.extend(run.iter().rev());
        uv.extend(back.iter().rev());
        ring.extend(up.iter().rev());
        uv.extend(t.iter().rev().map(|&v| [u, v]));
        let mut l = outline(ring, uv);
        if l.area < 0.0 {
            turn_round(&mut l);
        }
        self.edges.push(Edge {
            surfaces: (self.faces[face].surface, self.faces[face].surface),
            vertices: up,
            closed: false,
        });
        let seam = self.edges.len() - 1;
        let f = &mut self.faces[face];
        f.edges = rims.into_iter().flat_map(|e| [e, seam]).collect();
        if f.edges.len() == 2 {
            f.edges.push(seam);
        }
        (f.u_wraps, f.u_range, f.v_range) = (false, (u, u + turn), range);
        f.loops = Some(vec![l]);
    }

    /// Cuts open edges where the ends of others come to them.
    fn cut_at_corners(&mut self, gap: f64) {
        // A rim that will be in parts needs a face with a seam.
        for (e, f) in self.open() {
            if !self.edges[e].closed || self.faces[f].loops.is_some() {
                continue;
            }
            let row = self.row(e);
            let mut at: Vec<V3> = Vec::new();
            for c in self.corners() {
                let p = self.vertices[c];
                let new = at.iter().all(|q| v3::dist(*q, p) > gap);
                if new && self.on(p, &row, f, gap).is_some() {
                    at.push(p);
                }
            }
            if at.len() > 1 {
                self.seam(f);
            }
        }
        let corners = self.corners();
        let open = self.open();
        for (e, f) in open {
            let row = self.row(e);
            let edge = &self.edges[e];
            let own = [edge.vertices[0], edge.vertices[edge.vertices.len() - 1]];
            let ends = own.map(|v| self.vertices[v]);
            let mut at: Vec<(usize, f64, V3)> = Vec::new();
            for &c in &corners {
                let p = self.vertices[c];
                if !edge.closed && ends.iter().any(|q| v3::dist(*q, p) <= gap) {
                    continue;
                }
                if at.iter().any(|a| v3::dist(a.2, p) <= gap) {
                    continue;
                }
                if let Some((i, t)) = self.on(p, &row, f, gap) {
                    at.push((i, t, p));
                }
            }
            if !at.is_empty() {
                self.cut(e, f, at);
            }
        }
    }

    /// Makes corners of open edges that are within the gap one, in the middle
    /// of them; gives how far apart they were.
    fn join_corners(&mut self, gap: f64) -> f64 {
        let mut ends: Vec<usize> = Vec::new();
        for (e, _) in self.open() {
            let v = &self.edges[e].vertices;
            ends.extend([v[0], v[v.len() - 1]]);
        }
        ends.sort_unstable();
        ends.dedup();
        let mut to: Vec<usize> = (0..self.vertices.len()).collect();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for v in ends {
            let p = self.vertices[v];
            let near = |g: &&mut Vec<usize>| v3::dist(self.vertices[g[0]], p) <= gap;
            match groups.iter_mut().find(near) {
                Some(g) => g.push(v),
                None => groups.push(vec![v]),
            }
        }
        let mut most: f64 = 0.0;
        for g in groups.iter().filter(|g| g.len() > 1) {
            let first = self.vertices[g[0]];
            let sum = g
                .iter()
                .fold([0.0; 3], |a, &v| v3::add(a, self.vertices[v]));
            let off = g.iter().map(|&v| v3::dist(self.vertices[v], first));
            let off = off.fold(0.0, f64::max);
            most = most.max(off);
            if off > 1e-9 * (1.0 + v3::norm(first)) {
                self.vertices[g[0]] = v3::scale(sum, 1.0 / g.len() as f64);
            }
            g.iter().for_each(|&v| to[v] = g[0]);
        }
        for e in &mut self.edges {
            e.vertices.iter_mut().for_each(|v| *v = to[*v]);
            if e.vertices.len() > 2 {
                e.closed = e.vertices[0] == e.vertices[e.vertices.len() - 1];
            }
        }
        for l in self
            .faces
            .iter_mut()
            .flat_map(|f| f.loops.iter_mut().flatten())
        {
            l.vertices.iter_mut().for_each(|v| *v = to[*v]);
        }
        // What is no longer than the gap is nothing now.
        for (e, f) in self.open() {
            let row = self.row(e).points;
            let v = self.edges[e].vertices.clone();
            let long = row.iter().map(|p| v3::dist(*p, row[0])).fold(0.0, f64::max);
            if v[0] == v[v.len() - 1] && long <= gap {
                self.restate(f, &v, &[v[0]]);
                self.faces[f].edges.retain(|&x| x != e);
            }
        }
        most
    }

    /// Whether every point of either is on the other.
    fn together(&self, a: (usize, &Row), b: (usize, &Row), gap: f64) -> bool {
        let all = |r: &Row, f: usize, on: &Row| {
            let mut own = r.points.iter();
            own.all(|p| self.on(*p, on, f, gap).is_some())
        };
        // And those of two straight ones, which have only their ends.
        let middle = |r: &Row, on: &Row| {
            let m = v3::scale(v3::add(r.points[0], r.points[1]), 0.5);
            let (far, i, ..) = nearest(m, &on.points);
            far <= gap + on.sags[i] + r.sags[0]
        };
        all(a.1, b.0, b.1) && all(b.1, a.0, a.1) && middle(a.1, b.1) && middle(b.1, a.1)
    }

    /// Makes each two open edges that run along each other one.
    fn join_edges(&mut self, gap: f64) -> Result<f64, SewError> {
        let open: Vec<(usize, usize, Row)> = self
            .open()
            .into_iter()
            .map(|(e, f)| (e, f, self.row(e)))
            .collect();
        let ends = |e: usize| {
            let v = &self.edges[e].vertices;
            let (a, b) = (v[0], v[v.len() - 1]);
            (!self.edges[e].closed).then_some([a.min(b), a.max(b)])
        };
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        let mut taken = vec![false; open.len()];
        for i in 0..open.len() {
            for j in i + 1..open.len() {
                let (a, b) = (&open[i], &open[j]);
                if ends(a.0) != ends(b.0) || !self.together((a.1, &a.2), (b.1, &b.2), gap) {
                    continue;
                }
                if taken[i] || taken[j] {
                    return Err(SewError::Crowded(a.2.points[0]));
                }
                (taken[i], taken[j]) = (true, true);
                pairs.push((i, j));
            }
        }
        let mut most: f64 = 0.0;
        for (i, j) in pairs {
            // By the points of whichever has more.
            let (a, b) = if open[i].2.points.len() >= open[j].2.points.len() {
                (&open[i], &open[j])
            } else {
                (&open[j], &open[i])
            };
            let run = self.edges[a.0].vertices.clone();
            let closed = self.edges[a.0].closed;
            let other = &self.surfaces[self.faces[b.1].surface];
            let mut moved: Vec<(usize, V3)> = Vec::new();
            let inner = if closed && !self.is_corner(run[0]) {
                0..run.len() - 1
            } else {
                1..run.len() - 1
            };
            for &v in &run[inner] {
                let p = self.vertices[v];
                let (far, i, _, q) = nearest(p, &b.2.points);
                let mut q = q;
                if far <= b.2.sags[i] + 1e-9 * (1.0 + v3::norm(p)) {
                    q = match other.foot(p, None) {
                        Some(((u, v), ..)) => other.point(u, v),
                        None => p,
                    };
                }
                let off = v3::dist(p, q);
                most = most.max(off);
                if off > 1e-9 * (1.0 + v3::norm(p)) {
                    moved.push((v, v3::scale(v3::add(p, q), 0.5)));
                }
            }
            for (v, p) in moved {
                self.vertices[v] = p;
            }
            // The same way as the second went, for its loop to follow.
            let old = self.edges[b.0].vertices.clone();
            let against = if closed {
                let t = |v: usize| {
                    let (_, i, t, _) = nearest(self.vertices[v], &b.2.points);
                    i as f64 + t
                };
                let n = b.2.points.len() as f64 - 1.0;
                let steps = run.windows(2).map(|w| {
                    let d = t(w[1]) - t(w[0]);
                    d - n * (d / n).round()
                });
                steps.sum::<f64>() < 0.0
            } else {
                old[0] != run[0]
            };
            let mut there = run.clone();
            if against {
                there.reverse();
            }
            self.restate(b.1, &old, &there);
            // Its own points have moved, which its loop's parameters follow.
            self.restate(a.1, &run, &run);
            for e in &mut self.faces[b.1].edges {
                if *e == b.0 {
                    *e = a.0;
                }
            }
        }
        Ok(most)
    }

    fn is_corner(&self, v: usize) -> bool {
        let mut open = self.edges.iter().filter(|e| !e.closed);
        open.any(|e| e.vertices[0] == v || e.vertices[e.vertices.len() - 1] == v)
    }

    /// Closes flat openings.
    fn cap(&mut self, gap: f64) {
        // Rings of open edges.
        let mut left = self.open();
        let mut rings: Vec<(Vec<usize>, Vec<usize>, Vec<usize>)> = Vec::new();
        while let Some((e, f)) = left.pop() {
            let mut run = self.edges[e].vertices.clone();
            let (mut own, mut faces) = (vec![e], vec![f]);
            while run[0] != run[run.len() - 1] {
                let tail = run[run.len() - 1];
                let ends = |e: usize| {
                    let v = &self.edges[e].vertices;
                    [v[0], v[v.len() - 1]]
                };
                let mut next = left.iter().enumerate();
                let next = next.find(|(_, (e, _))| ends(*e).contains(&tail));
                let Some((k, &(e, f))) = next else { break };
                left.swap_remove(k);
                let mut more = self.edges[e].vertices.clone();
                if more[0] != tail {
                    more.reverse();
                }
                run.extend(&more[1..]);
                own.push(e);
                faces.push(f);
            }
            if run[0] == run[run.len() - 1] && run.len() > 3 {
                run.pop();
                rings.push((own, run, faces));
            }
        }
        // Those that are flat, with what they are flat in.
        let flat = |run: &[usize]| {
            let p: Vec<V3> = run.iter().map(|&v| self.vertices[v]).collect();
            let sum = p.iter().fold([0.0; 3], |a, p| v3::add(a, *p));
            let c = v3::scale(sum, 1.0 / p.len() as f64);
            let mut n = [0.0; 3];
            for i in 0..p.len() {
                let (a, b) = (v3::sub(p[i], c), v3::sub(p[(i + 1) % p.len()], c));
                n = v3::add(n, v3::cross(a, b));
            }
            let size = p.iter().map(|q| v3::dist(*q, c)).fold(0.0, f64::max);
            let twice = v3::norm(n);
            let n = v3::normalize(n).filter(|_| twice > 1e-9 * size * size)?;
            let off = p.iter().map(|q| v3::dot(v3::sub(*q, c), n).abs());
            let off = off.fold(0.0, f64::max);
            (off <= gap.max(1e-9 * size)).then_some((c, n))
        };
        type Flat = (Vec<usize>, Vec<usize>, V3, V3);
        let mut found: Vec<Flat> = Vec::new();
        for (own, run, faces) in rings {
            let Some((c, n)) = flat(&run) else { continue };
            // A flat sheet's own outline is no opening.
            let lies = |f: &usize| match self.surfaces[self.faces[*f].surface] {
                Surface::Plane { origin, normal, .. } => {
                    v3::norm(v3::cross(normal, n)) < 1e-9
                        && v3::dot(v3::sub(origin, c), n).abs() <= gap
                }
                _ => false,
            };
            if !faces.iter().all(lies) {
                found.push((own, run, c, n));
            }
        }
        // In one plane, those within others are holes in them.
        let mut done = vec![false; found.len()];
        for i in 0..found.len() {
            if done[i] {
                continue;
            }
            let (c, n) = (found[i].2, found[i].3);
            let plane = Surface::plane(c, n);
            let level = |f: &Flat| {
                v3::norm(v3::cross(f.3, n)) < 1e-6 && v3::dot(v3::sub(f.2, c), n).abs() <= gap
            };
            let group: Vec<usize> = (i..found.len())
                .filter(|&j| !done[j] && (j == i || level(&found[j])))
                .collect();
            let loops: Vec<TrimLoop> = group
                .iter()
                .map(|&j| {
                    let run = &found[j].1;
                    let uv = run.iter().map(|&v| {
                        let (u, v) = plane.invert(self.vertices[v]).unwrap_or_default();
                        [u, v]
                    });
                    outline(run.clone(), uv.collect())
                })
                .collect();
            let within =
                |a: usize, b: usize| a != b && loops[b].contains(loops[a].uv[0], (None, None));
            let depth: Vec<usize> = (0..group.len())
                .map(|a| (0..group.len()).filter(|&b| within(a, b)).count())
                .collect();
            for a in (0..group.len()).filter(|&a| depth[a].is_multiple_of(2)) {
                let mut edges = found[group[a]].0.clone();
                for b in 0..group.len() {
                    if depth[b] == depth[a] + 1 && within(b, a) {
                        edges.extend(&found[group[b]].0);
                    }
                }
                let (u, v) = range(&loops[a].uv);
                self.surfaces.push(plane.clone());
                self.faces.push(Face {
                    surface: self.surfaces.len() - 1,
                    edges,
                    flipped: false,
                    u_range: u,
                    v_range: v,
                    u_wraps: false,
                    v_wraps: false,
                    loops: None,
                });
            }
            group.iter().for_each(|&j| done[j] = true);
        }
    }

    /// Turns faces so that each two that meet agree which side is out, and
    /// closed ones so that out is out.
    fn turn_outwards(&mut self) -> Result<(), SewError> {
        // Each face by itself as triangles, by the body's own vertices where
        // they are on its edges.
        let size = self.vertices.iter().flatten();
        let size = size.fold(0.0f64, |a, c| a.max(c.abs()));
        let mut meshes: Vec<Vec<[V3; 3]>> = Vec::new();
        let mut sides: Vec<HashMap<(usize, usize), usize>> = Vec::new();
        for (i, f) in self.faces.iter().enumerate() {
            let mut one = Work {
                surfaces: vec![self.surfaces[f.surface].clone()],
                ..Work::default()
            };
            let mut number: HashMap<usize, usize> = HashMap::new();
            let mut back: Vec<usize> = Vec::new();
            let mut keep = |v: &mut usize| {
                *v = *number.entry(*v).or_insert_with(|| {
                    back.push(*v);
                    back.len() - 1
                });
            };
            let mut face = Face {
                surface: 0,
                ..f.clone()
            };
            let mut edges: Vec<usize> = Vec::new();
            for e in &mut face.edges {
                let k = edges.iter().position(|x| x == e).unwrap_or_else(|| {
                    edges.push(*e);
                    edges.len() - 1
                });
                *e = k;
            }
            for e in edges {
                let mut e = self.edges[e].clone();
                e.surfaces = (0, 0);
                e.vertices.iter_mut().for_each(&mut keep);
                one.edges.push(e);
            }
            let own = face.loops.iter_mut().flatten();
            own.flat_map(|l| &mut l.vertices).for_each(&mut keep);
            one.vertices = back.iter().map(|&v| self.vertices[v]).collect();
            let given = one.vertices.len();
            let body = Body::from_parts(one.surfaces, one.vertices, one.edges, vec![face]);
            let (mesh, report) = body.tessellate(1e-3 * size);
            if report.carried_through > 0 || report.triangles == 0 {
                return Err(SewError::Face(i));
            }
            let (Some(p), Some(index)) = (mesh.get_attribute("position"), &mesh.index) else {
                return Err(SewError::Face(i));
            };
            let at = |v: u32| [0, 1, 2].map(|k| f64::from(p.array[3 * v as usize + k]));
            let mut tris = Vec::new();
            let mut ways: HashMap<(usize, usize), usize> = HashMap::new();
            for t in index.as_chunks::<3>().0 {
                tris.push(t.map(at));
                for k in 0..3 {
                    let (a, b) = (t[k] as usize, t[(k + 1) % 3] as usize);
                    if a < given && b < given {
                        *ways.entry((back[a], back[b])).or_default() += 1;
                    }
                }
            }
            meshes.push(tris);
            sides.push(ways);
        }
        // Which way each face goes along an edge.
        let goes = |f: usize, e: usize| {
            let mut sum = 0i64;
            for w in self.edges[e].vertices.windows(2) {
                let n = |a: usize, b: usize| sides[f].get(&(a, b)).copied().unwrap_or(0) as i64;
                sum += (n(w[0], w[1]) - n(w[1], w[0])).signum();
            }
            sum.signum()
        };
        let uses = self.uses();
        let mut beside: Vec<Vec<(usize, bool)>> = vec![Vec::new(); self.faces.len()];
        for (e, f) in uses.iter().enumerate() {
            let &[f, g] = f.as_slice() else { continue };
            if f == g {
                // Its two sides of a seam go against each other.
                if goes(f, e) != 0 {
                    return Err(SewError::OneSided);
                }
                continue;
            }
            let (a, b) = (goes(f, e), goes(g, e));
            if a == 0 || b == 0 {
                return Err(SewError::Face(if a == 0 { f } else { g }));
            }
            beside[f].push((g, a == b));
            beside[g].push((f, a == b));
        }
        let mut turned: Vec<Option<bool>> = vec![None; self.faces.len()];
        let mut shells: Vec<Vec<usize>> = Vec::new();
        for first in 0..self.faces.len() {
            if turned[first].is_some() {
                continue;
            }
            turned[first] = Some(false);
            let mut shell = vec![first];
            let mut k = 0;
            while k < shell.len() {
                let f = shell[k];
                let own = turned[f].unwrap_or(false);
                for &(g, same) in &beside[f] {
                    match turned[g] {
                        None => {
                            turned[g] = Some(own != same);
                            shell.push(g);
                        }
                        Some(t) if t != (own != same) => return Err(SewError::OneSided),
                        _ => {}
                    }
                }
                k += 1;
            }
            shells.push(shell);
        }
        let shut = |s: &Vec<usize>| {
            let mut own = s.iter().flat_map(|&f| &self.faces[f].edges);
            own.all(|&e| uses[e].len() == 2)
        };
        let closed: Vec<bool> = shells.iter().map(shut).collect();
        for (i, s) in shells.iter().enumerate() {
            if !closed[i] {
                continue;
            }
            let o = meshes[s[0]][0][0];
            let mut volume = 0.0;
            for &f in s {
                let sign = if turned[f] == Some(true) { -1.0 } else { 1.0 };
                for t in &meshes[f] {
                    let [a, b, c] = t.map(|p| v3::sub(p, o));
                    volume += sign * v3::dot(a, v3::cross(b, c));
                }
            }
            // One inside another is a hollow in it.
            let depth = (0..shells.len())
                .filter(|&j| j != i && closed[j])
                .filter(|&j| {
                    let all = shells[j].iter().flat_map(|&f| &meshes[f]);
                    encloses(all, o)
                })
                .count();
            if (volume < 0.0) != (depth % 2 == 1) {
                for &f in s {
                    turned[f] = turned[f].map(|t| !t);
                }
            }
        }
        for (f, t) in self.faces.iter_mut().zip(turned) {
            f.flipped ^= t == Some(true);
        }
        Ok(())
    }
}

/// Whether a point is inside closed triangles, by how often a ray leaves them.
fn encloses<'a>(tris: impl Iterator<Item = &'a [V3; 3]>, p: V3) -> bool {
    // Along no edge anyone would draw.
    let d = [0.574_31, 0.329_17, 0.749_53];
    let mut odd = false;
    for [a, b, c] in tris {
        let (e, f) = (v3::sub(*b, *a), v3::sub(*c, *a));
        let h = v3::cross(d, f);
        let det = v3::dot(e, h);
        if det == 0.0 {
            continue;
        }
        let s = v3::sub(p, *a);
        let u = v3::dot(s, h) / det;
        let q = v3::cross(s, e);
        let v = v3::dot(d, q) / det;
        odd ^= u >= 0.0 && v >= 0.0 && u + v < 1.0 && v3::dot(f, q) / det > 0.0;
    }
    odd
}

/// Where a point is on a surface, near where it should be; there, where the
/// search ends up elsewhere.
fn beside(s: &Surface, p: V3, near: [f64; 2]) -> [f64; 2] {
    let near = (near[0], near[1]);
    let at = match s {
        Surface::Nurbs(n) => {
            let off = |at: (f64, f64)| v3::dist(n.point(at.0, at.1), p);
            if off(near) <= 1e-9 * (1.0 + v3::norm(p)) {
                return [near.0, near.1];
            }
            let at = s.foot(p, Some(near)).map(|f| f.0);
            // Beside a pole the search may end up on it.
            at.filter(|at| {
                let near_by = |x: f64, y: f64, d: (f64, f64)| (x - y).abs() <= 0.1 * (d.1 - d.0);
                off(*at) <= off(near)
                    && near_by(at.0, near.0, n.domain_u())
                    && near_by(at.1, near.1, n.domain_v())
            })
            .map(|(mut u, mut v)| {
                // Along a side it stays on that side.
                let (du, dv) = (n.domain_u(), n.domain_v());
                if near.0 == du.0 || near.0 == du.1 {
                    u = near.0;
                }
                if near.1 == dv.0 || near.1 == dv.1 {
                    v = near.1;
                }
                (u, v)
            })
        }
        _ if s.parameter_degenerate_at(p) => None,
        _ => s.invert_near(p, near),
    };
    let (u, v) = at.unwrap_or(near);
    [u, v]
}

/// Sews bodies together where their open edges run along each other.
///
/// The edges need not end at the same places: a long one takes several short
/// ones. Which way each sheet faces does not matter, for what comes out faces
/// outwards all round. Three sheets along one edge are refused.
///
/// ```
/// use threers::brep::{sew, Body, SewOptions};
/// use threers::nurbs::{blend, construct::cylinder, BlendOptions, Side};
///
/// // Two pipes, one off to the side, and a smooth transition between them.
/// let a = cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, 2.0);
/// let b = cylinder([1.5, 0.0, 5.0], [0.0, 0.0, 1.0], 0.6, 2.0);
/// let between = blend(&a, Side::VHigh, &b, Side::VLow, &BlendOptions::default())?;
/// let sheets = [a, between, b].map(|s| Body::sheet(&s, 1e-3));
/// // With the two ends closed it is a solid.
/// let solid = sew(&sheets, &SewOptions::within(1e-6).capped())?.solid()?;
/// assert_eq!(solid.faces().len(), 5);
/// assert!(solid.tessellate(1e-3).1.is_closed());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn sew(sheets: &[Body], options: &SewOptions) -> Result<Sewn, SewError> {
    let gap = options.gap;
    if !(gap > 0.0 && gap.is_finite()) {
        return Err(SewError::Size(gap));
    }
    let mut w = Work::default();
    sheets.iter().for_each(|b| w.take(b));
    if w.faces.is_empty() {
        return Err(SewError::Empty);
    }
    w.cut_at_corners(gap);
    let corners = w.join_corners(gap);
    let edges = w.join_edges(gap)?;
    if options.cap {
        w.cap(gap);
    }
    w.turn_outwards()?;
    let body = w.body();
    let mut uses = vec![0; body.edges().len()];
    for f in body.faces() {
        f.edges.iter().for_each(|&e| uses[e] += 1);
    }
    Ok(Sewn {
        open: (0..uses.len()).filter(|&e| uses[e] == 1).collect(),
        body,
        gap: corners.max(edges),
    })
}

#[cfg(test)]
#[path = "sew_tests.rs"]
mod tests;
