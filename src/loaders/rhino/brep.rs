//! Joined, trimmed surfaces, and what the solid kernel makes of them.

use super::shape::{Laid, RhinoCurve, RhinoSurface};
use super::{fail, RhinoError};
use crate::brep::body::Edge;
use crate::brep::patch;
use crate::brep::{Body, Face, Surface, TrimLoop};
use crate::nurbs::{v3, V3};
use std::f64::consts::{FRAC_PI_2, PI};

/// A boundary representation as Rhino keeps it: faces on surfaces, bounded
/// by loops of trims, each a curve in the surface's parameters lying along
/// an edge in space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RhinoBrep {
    pub trim_curves: Vec<Option<RhinoCurve>>,
    pub curves: Vec<Option<RhinoCurve>>,
    pub surfaces: Vec<Option<RhinoSurface>>,
    pub vertices: Vec<V3>,
    pub edges: Vec<RhinoEdge>,
    pub trims: Vec<RhinoTrim>,
    pub loops: Vec<RhinoLoop>,
    pub faces: Vec<RhinoFace>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RhinoEdge {
    pub curve: Option<usize>,
    /// Whether the edge runs against its curve.
    pub reversed: bool,
    /// The part of the curve it is.
    pub range: (f64, f64),
    pub from: Option<usize>,
    pub to: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RhinoTrim {
    /// In the face's surface's parameters.
    pub curve: Option<usize>,
    pub range: (f64, f64),
    pub reversed: bool,
    /// None where the surface shrinks to a point.
    pub edge: Option<usize>,
    /// Whether the trim runs against its edge.
    pub backwards: bool,
    pub from: Option<usize>,
    /// Whether it lies along a side of the surface that is one point.
    pub singular: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RhinoLoop {
    pub trims: Vec<usize>,
    pub outer: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RhinoFace {
    pub loops: Vec<usize>,
    pub surface: Option<usize>,
    /// Whether the outside is against the surface's normal.
    pub reversed: bool,
}

fn get<T>(v: &[Option<T>], i: Option<usize>) -> Result<&T, RhinoError> {
    i.and_then(|i| v.get(i))
        .and_then(Option::as_ref)
        .ok_or(RhinoError("a B-rep names a part it has not".into()))
}

/// A trim on its way round: its edge, and where its points are in the
/// surface's parameters.
pub(super) struct Walk {
    edge: Option<usize>,
    /// Against its edge.
    backwards: bool,
    vertices: Vec<usize>,
    uv: Vec<[f64; 2]>,
}

/// A face laid out: its surface as the kernel has it, and its loops there,
/// each whether it is the outer one and its trims.
pub(super) struct Part {
    pub laid: Laid,
    pub loops: Vec<(bool, Vec<Walk>)>,
    pub flipped: bool,
}

impl Part {
    /// Its outlines, seams and all.
    pub(super) fn rings(&self) -> patch::Rings {
        let points = |w: &Walk| {
            let n = w.vertices.len() - 1;
            let points = w
                .vertices
                .iter()
                .map(|&v| Some(v))
                .zip(w.uv.iter().copied());
            points.take(n).collect::<Vec<_>>()
        };
        let ring = |l: &(bool, Vec<Walk>)| l.1.iter().flat_map(points).collect();
        self.loops.iter().map(ring).collect()
    }
}

impl RhinoBrep {
    /// Whether every part named is there.
    pub(super) fn check(&self) -> Result<(), RhinoError> {
        let vertex = |v: Option<usize>| v.is_some_and(|v| v < self.vertices.len());
        for e in &self.edges {
            // An edge no face uses may be a leaving.
            let unused = e.curve.is_none();
            if !unused {
                get(&self.curves, e.curve)?;
            }
            if !unused && !(vertex(e.from) && vertex(e.to) && e.range.0 < e.range.1) {
                return fail("a B-rep with an edge between nothing");
            }
        }
        for f in &self.faces {
            get(&self.surfaces, f.surface)?;
            for &l in &f.loops {
                let Some(l) = self.loops.get(l) else {
                    return fail("a B-rep names a loop it has not");
                };
                for &t in &l.trims {
                    let Some(t) = self.trims.get(t) else {
                        return fail("a B-rep names a trim it has not");
                    };
                    get(&self.trim_curves, t.curve)?;
                    let edge = t.edge.map(|e| self.edges.get(e));
                    if !vertex(t.from)
                        || t.range.0 >= t.range.1
                        || edge.is_some_and(|e| e.is_none_or(|e| e.curve.is_none()))
                    {
                        return fail("a B-rep with a trim along nothing");
                    }
                }
            }
        }
        Ok(())
    }

    /// The solid (or sheet) in this library's kernel, to cut, measure and
    /// tessellate. Planes, cylinders, cones, spheres and tori come as those,
    /// other surfaces as splines, all exact; edges are followed within
    /// `tolerance`.
    pub fn to_body(&self, tolerance: f64) -> Result<Body, RhinoError> {
        let (vertices, parts) = self.parts(tolerance)?;
        let mut surfaces = Vec::new();
        let mut faces = Vec::new();
        let mut runs: Vec<Option<Vec<usize>>> = vec![None; self.edges.len()];
        let mut sides: Vec<Vec<usize>> = vec![Vec::new(); self.edges.len()];
        for part in parts {
            let index = surfaces.len();
            for w in part.loops.iter().flat_map(|l| &l.1) {
                if let Some(e) = w.edge {
                    runs[e].get_or_insert_with(|| {
                        let mut v = w.vertices.clone();
                        if w.backwards {
                            v.reverse();
                        }
                        v
                    });
                }
            }
            let face = lay(&part.laid.surface, index, part.loops, part.flipped)?;
            for &e in &face.edges {
                sides[e].push(index);
            }
            surfaces.push(part.laid.surface);
            faces.push(face);
        }
        // Only the edges faces have, by new numbers: a seam a face closes
        // over is none.
        let mut edges = Vec::new();
        let mut number = vec![usize::MAX; self.edges.len()];
        for (i, s) in sides.iter().enumerate() {
            let (Some(&a), Some(run)) = (s.first(), &runs[i]) else {
                continue;
            };
            number[i] = edges.len();
            edges.push(Edge {
                surfaces: (a, *s.get(1).unwrap_or(&a)),
                vertices: run.clone(),
                closed: run[0] == run[run.len() - 1],
            });
        }
        for f in &mut faces {
            for e in &mut f.edges {
                *e = number[*e];
            }
        }
        Ok(Body::from_parts(surfaces, vertices, edges, faces))
    }

    /// Every vertex, those along the edges after the corners, and every
    /// face laid out over them.
    pub(super) fn parts(&self, tolerance: f64) -> Result<(Vec<V3>, Vec<Part>), RhinoError> {
        if !(tolerance > 0.0 && tolerance.is_finite()) {
            return fail("the tolerance is not a positive number");
        }
        self.check()?;
        let mut vertices = self.vertices.clone();
        // Each edge as points, with how far along each is.
        let mut runs: Vec<Option<(Vec<usize>, Vec<f64>)>> = Vec::new();
        for e in &self.edges {
            let (Some(c), Some(from), Some(to)) = (e.curve, e.from, e.to) else {
                runs.push(None);
                continue;
            };
            let curve = get(&self.curves, Some(c))?;
            let mut t = curve.sample(e.range, tolerance);
            if from == to && t.len() < 4 {
                let across = e.range.1 - e.range.0;
                t = (0..=8)
                    .map(|i| e.range.0 + across * i as f64 / 8.0)
                    .collect();
            }
            if e.reversed {
                t.reverse();
            }
            let (a, b) = (t[0], t[t.len() - 1]);
            let mut run = vec![from];
            for &t in &t[1..t.len() - 1] {
                run.push(vertices.len());
                vertices.push(curve.point(t));
            }
            run.push(to);
            runs.push(Some((run, t.iter().map(|t| (t - a) / (b - a)).collect())));
        }
        let mut parts = Vec::new();
        for f in &self.faces {
            let source = get(&self.surfaces, f.surface)?;
            let laid = source.laid()?;
            let mut loops = Vec::new();
            for &l in &f.loops {
                let l = &self.loops[l];
                let walk = self.walk(l, &laid, &runs, &vertices)?;
                if !walk.is_empty() {
                    loops.push((l.outer, walk));
                }
            }
            let flipped = f.reversed != self.against(f, source, &laid)?;
            parts.push(Part {
                laid,
                loops,
                flipped,
            });
        }
        Ok((vertices, parts))
    }

    /// A loop's trims, laid along their edges' points.
    fn walk(
        &self,
        l: &RhinoLoop,
        laid: &Laid,
        runs: &[Option<(Vec<usize>, Vec<f64>)>],
        vertices: &[V3],
    ) -> Result<Vec<Walk>, RhinoError> {
        let mut out = Vec::new();
        for &t in &l.trims {
            let t = &self.trims[t];
            let c = get(&self.trim_curves, t.curve)?;
            // Near where Rhino has it, for the trim runs along its own way:
            // that settles which side of a seam, and which way from a pole.
            let near = |s: f64| {
                let s = if t.reversed { 1.0 - s } else { s };
                let p = c.point(t.range.0 + (t.range.1 - t.range.0) * s);
                laid.near([p[0], p[1]])
            };
            let mut w = Walk {
                edge: t.edge,
                backwards: t.backwards,
                vertices: Vec::new(),
                uv: Vec::new(),
            };
            match t.edge.and_then(|e| runs[e].as_ref()) {
                Some((run, along)) => {
                    let n = run.len();
                    for k in 0..n {
                        let (v, s) = if t.backwards {
                            (run[n - 1 - k], 1.0 - along[n - 1 - k])
                        } else {
                            (run[k], along[k])
                        };
                        w.vertices.push(v);
                        w.uv.push(place(&laid.surface, vertices[v], near(s)));
                    }
                }
                None => {
                    let Some(v) = t.from else { continue };
                    w.vertices = vec![v, v];
                    w.uv = vec![
                        place(&laid.surface, vertices[v], near(0.0)),
                        place(&laid.surface, vertices[v], near(1.0)),
                    ];
                }
            }
            out.push(w);
        }
        Ok(out)
    }

    /// Whether the surface as laid out has its normal against Rhino's.
    fn against(
        &self,
        f: &RhinoFace,
        source: &RhinoSurface,
        laid: &Laid,
    ) -> Result<bool, RhinoError> {
        // A spline is laid out by its own parameters: that says.
        if let Surface::Nurbs(_) = laid.surface {
            return Ok(laid.swap != (laid.by[0] * laid.by[1] < 0.0));
        }
        // Tried at trim points first, then across the domain, for some may
        // be where there is no normal.
        let mut tries = Vec::new();
        for &l in &f.loops {
            for &t in &self.loops[l].trims {
                let t = &self.trims[t];
                let c = get(&self.trim_curves, t.curve)?;
                let p = c.point(0.5 * (t.range.0 + t.range.1));
                tries.push([p[0], p[1]]);
            }
        }
        let d = source.domains();
        for s in [0.5, 0.31, 0.73] {
            tries.push([0, 1].map(|k| d[k].0 + (d[k].1 - d[k].0) * s));
        }
        for p in tries {
            let at = place(&laid.surface, source.point(p[0], p[1]), laid.near(p));
            let ours = laid.surface.normal(at[0], at[1]);
            if let (Some(a), Some(b)) = (source.normal(p[0], p[1]), ours) {
                let same = v3::dot(a, b);
                if same.abs() > 0.5 {
                    return Ok(same < 0.0);
                }
            }
        }
        fail("a surface with no normal to be found")
    }

    /// The solid between a set of outlines, the first the outermost, and the
    /// same moved: outlines flat in `x` and `y`, `y` being `up`.
    pub(super) fn extruded(
        contours: &[RhinoCurve],
        from: V3,
        to: V3,
        up: V3,
        caps: [bool; 2],
    ) -> Result<RhinoBrep, RhinoError> {
        let way = v3::sub(to, from);
        let (Some(z), Some(y)) = (v3::normalize(way), v3::normalize(up)) else {
            return fail("an extrusion going nowhere");
        };
        let x = v3::cross(y, z);
        let put = |p: V3| v3::add(from, v3::add(v3::scale(x, p[0]), v3::scale(y, p[1])));
        let mut b = RhinoBrep::default();
        let mut ends: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        let line = |a: [f64; 2], b: [f64; 2]| RhinoCurve::Line {
            from: [a[0], a[1], 0.0],
            to: [b[0], b[1], 0.0],
            domain: (0.0, 1.0),
        };
        for (which, contour) in contours.iter().enumerate() {
            let flat = contour.pieces();
            let (Some(first), Some(last)) = (flat.first(), flat.last()) else {
                return fail("an extrusion of no outline");
            };
            let (a, z) = (first.point(first.domain().0), last.point(last.domain().1));
            let ring: Vec<V3> = contour.points(1e-3 * (1.0 + v3::norm(a)));
            let size = ring.iter().fold(0.0f64, |m, p| m.max(v3::dist(*p, a)));
            let closed = v3::dist(a, z) <= 1e-6 * size;
            for p in &ring {
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            // Outlines go round with the first counter-clockwise; a wall's
            // outside is to the right of it.
            let twice: f64 = (0..ring.len())
                .map(|i| {
                    let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
                    p[0] * q[1] - p[1] * q[0]
                })
                .sum();
            let inwards = closed && (twice < 0.0) == (which == 0);
            let (n, base) = (flat.len(), b.vertices.len());
            let corners = if closed { n } else { n + 1 };
            for i in 0..corners {
                let p = match flat.get(i) {
                    Some(c) => c.point(c.domain().0),
                    None => z,
                };
                b.vertices.push(put(p));
                b.vertices.push(v3::add(put(p), way));
            }
            let corner = |i: usize, top: usize| base + 2 * (i % corners) + top;
            let uprights = b.edges.len();
            for i in 0..corners {
                let (p, q) = (b.vertices[corner(i, 0)], b.vertices[corner(i, 1)]);
                b.curves.push(Some(RhinoCurve::Line {
                    from: p,
                    to: q,
                    domain: (0.0, 1.0),
                }));
                b.edges.push(RhinoEdge {
                    curve: Some(b.curves.len() - 1),
                    reversed: false,
                    range: (0.0, 1.0),
                    from: Some(corner(i, 0)),
                    to: Some(corner(i, 1)),
                });
            }
            let mut rims: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
            for (i, c) in flat.iter().enumerate() {
                let bottom = c.placed(&put);
                let d = c.domain();
                for (top, rim) in rims.iter_mut().enumerate() {
                    let lift = v3::scale(way, top as f64);
                    b.curves.push(Some(bottom.placed(&|p| v3::add(p, lift))));
                    rim.push(b.edges.len());
                    b.edges.push(RhinoEdge {
                        curve: Some(b.curves.len() - 1),
                        reversed: false,
                        range: d,
                        from: Some(corner(i, top)),
                        to: Some(corner(i + 1, top)),
                    });
                }
                b.surfaces.push(Some(RhinoSurface::Sum {
                    base: [0.0; 3],
                    a: Box::new(bottom),
                    b: Box::new(RhinoCurve::Line {
                        from: [0.0; 3],
                        to: way,
                        domain: (0.0, 1.0),
                    }),
                }));
                let sides = [
                    (
                        line([d.0, 0.0], [d.1, 0.0]),
                        rims[0][i],
                        false,
                        corner(i, 0),
                    ),
                    (
                        line([d.1, 0.0], [d.1, 1.0]),
                        uprights + (i + 1) % corners,
                        false,
                        corner(i + 1, 0),
                    ),
                    (
                        line([d.1, 1.0], [d.0, 1.0]),
                        rims[1][i],
                        true,
                        corner(i + 1, 1),
                    ),
                    (
                        line([d.0, 1.0], [d.0, 0.0]),
                        uprights + i,
                        true,
                        corner(i, 1),
                    ),
                ];
                b.close(sides.to_vec(), inwards, true);
            }
            for (end, rim) in ends.iter_mut().zip(&rims) {
                let sides = flat.iter().zip(rim).map(|(c, &e)| {
                    let from = b.edges[e].from.unwrap_or(0);
                    (c.clone(), e, false, from)
                });
                let sides: Vec<_> = sides.collect();
                if closed {
                    end.push(b.ring(sides, which == 0));
                }
            }
        }
        for (top, loops) in ends.into_iter().enumerate() {
            if !caps[top] || loops.len() != contours.len() {
                // Loops of a cap there is not are left unused.
                continue;
            }
            b.surfaces.push(Some(RhinoSurface::Plane {
                origin: v3::add(from, v3::scale(way, top as f64)),
                x,
                y,
                domains: [(lo[0], hi[0]), (lo[1], hi[1])],
                extents: [(lo[0], hi[0]), (lo[1], hi[1])],
            }));
            b.faces.push(RhinoFace {
                loops,
                surface: Some(b.surfaces.len() - 1),
                reversed: top == 0,
            });
        }
        b.check()?;
        Ok(b)
    }

    /// A loop of trims: each its curve, its edge, whether against it, and
    /// the vertex it starts at.
    fn ring(&mut self, sides: Vec<(RhinoCurve, usize, bool, usize)>, outer: bool) -> usize {
        let mut trims = Vec::new();
        for (curve, edge, backwards, from) in sides {
            trims.push(self.trims.len());
            self.trims.push(RhinoTrim {
                curve: Some(self.trim_curves.len()),
                range: curve.domain(),
                reversed: false,
                edge: Some(edge),
                backwards,
                from: Some(from),
                singular: false,
            });
            self.trim_curves.push(Some(curve));
        }
        self.loops.push(RhinoLoop { trims, outer });
        self.loops.len() - 1
    }

    /// A face of one loop on the last surface.
    fn close(&mut self, sides: Vec<(RhinoCurve, usize, bool, usize)>, reversed: bool, outer: bool) {
        let l = self.ring(sides, outer);
        self.faces.push(RhinoFace {
            loops: vec![l],
            surface: Some(self.surfaces.len() - 1),
            reversed,
        });
    }
}

/// Where a point is on a surface: of the parameters that are the same place,
/// those nearest `near`.
fn place(s: &Surface, p: V3, near: [f64; 2]) -> [f64; 2] {
    if let Surface::Nurbs(n) = s {
        let (du, dv) = (n.domain_u(), n.domain_v());
        let near = [near[0].clamp(du.0, du.1), near[1].clamp(dv.0, dv.1)];
        // On a side or at a point of the surface what is asked for is as
        // good, and a search might come out at the other side.
        let off = v3::dist(n.point(near[0], near[1]), p);
        if off <= 1e-9 * (1.0 + v3::norm(p)) {
            return near;
        }
        let sides = [
            near[0] == du.0 || near[0] == du.1,
            near[1] == dv.0 || near[1] == dv.1,
        ];
        let foot = s.foot(p, Some((near[0], near[1])));
        let Some(((mut u, mut v), ..)) = foot else {
            return near;
        };
        // Along a side it stays on that side.
        if sides[0] {
            u = near[0];
        }
        if sides[1] {
            v = near[1];
        }
        let w = [0.25 * (du.1 - du.0), 0.25 * (dv.1 - dv.0)];
        if (u - near[0]).abs() > w[0] || (v - near[1]).abs() > w[1] {
            return near;
        }
        return [u, v];
    }
    let Some((mut u, mut v)) = s.invert(p) else {
        return near;
    };
    let pole = match s {
        Surface::Cone { apex, .. } => v3::dist(p, *apex) <= 1e-9 * (1.0 + v3::norm(p)),
        Surface::Sphere { .. } => FRAC_PI_2 - v.abs() < 1e-7,
        _ => false,
    };
    let (pu, pv) = s.period();
    if pole {
        u = near[0];
    } else if let Some(t) = pu {
        u += t * ((near[0] - u) / t).round();
    }
    if let Some(t) = pv {
        v += t * ((near[1] - v) / t).round();
    }
    [u, v]
}

fn area(uv: &[[f64; 2]]) -> f64 {
    let turn = |i: usize| {
        let (a, b) = (uv[i], uv[(i + 1) % uv.len()]);
        a[0] * b[1] - a[1] * b[0]
    };
    (0..uv.len()).map(turn).sum::<f64>() / 2.0
}

/// A face as the kernel states one: planes by their edges, a band or a whole
/// surface that closes on itself by its extent, anything else by its loops.
fn lay(
    surface: &Surface,
    index: usize,
    loops: Vec<(bool, Vec<Walk>)>,
    flipped: bool,
) -> Result<Face, RhinoError> {
    let mut face = Face {
        surface: index,
        edges: Vec::new(),
        flipped,
        u_range: (0.0, 0.0),
        v_range: (0.0, 0.0),
        u_wraps: false,
        v_wraps: false,
        loops: None,
    };
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in loops.iter().flat_map(|l| &l.1).flat_map(|w| &w.uv) {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if lo[0] > hi[0] {
        return fail("a face without a boundary");
    }
    face.u_range = (lo[0], hi[0]);
    face.v_range = (lo[1], hi[1]);
    let uses: Vec<usize> = loops
        .iter()
        .flat_map(|l| &l.1)
        .filter_map(|w| w.edge)
        .collect();
    let seam = |e: usize| uses.iter().filter(|&&x| x == e).count() > 1;
    let mut own = uses.clone();
    own.sort_unstable();
    own.dedup();
    let (cu, cv) = surface.closure();
    let round = [cu, cv];
    // Splines are said by their loops: one that closes need not go round
    // evenly, as the kernel's grid for a band does.
    let even = !matches!(surface, Surface::Nurbs(_)) && (cu.is_some() || cv.is_some());
    if let ([(_, walk)], true) = (loops.as_slice(), even) {
        let whole = [0, 1].map(|k| round[k].is_some_and(|t| (hi[k] - lo[k] - t).abs() < 1e-6 * t));
        // Which way a side runs: 0 along `u`, 1 along `v`.
        let runs = |w: &Walk, k: usize| {
            let within = 1e-6 * (hi[1 - k] - lo[1 - k]);
            w.uv.iter()
                .all(|p| (p[1 - k] - w.uv[0][1 - k]).abs() <= within)
        };
        // Every side that is no seam goes along what closes, all the way
        // round: a rim in parts is stated by them.
        let rim = |w: &Walk| match w.edge {
            Some(e) if !seam(e) => {
                w.vertices[0] == w.vertices[w.vertices.len() - 1]
                    && (0..2).any(|k| whole[k] && runs(w, k))
            }
            _ => true,
        };
        let seams = own.iter().any(|&e| seam(e));
        if seams && (whole[0] || whole[1]) && walk.iter().all(rim) {
            face.edges = own.into_iter().filter(|&e| !seam(e)).collect();
            if whole[0] {
                face.u_wraps = true;
                face.u_range = (-PI, PI);
            }
            if whole[1] {
                face.v_wraps = true;
                face.v_range = (-PI, PI);
            }
            return Ok(face);
        }
    }
    if matches!(surface, Surface::Plane { .. }) {
        // A disc turned from a line has a seam; flat, it needs none.
        face.edges = own.into_iter().filter(|&e| !seam(e)).collect();
        return Ok(face);
    }
    // A seam bounds its face on either side, and is said so.
    face.edges = own
        .iter()
        .flat_map(|&e| std::iter::repeat_n(e, 1 + seam(e) as usize))
        .collect();
    let mut rings = Vec::new();
    for (outer, walk) in loops {
        let (mut vertices, mut uv): (Vec<usize>, Vec<[f64; 2]>) = (Vec::new(), Vec::new());
        let mut push = |v: usize, p: [f64; 2]| {
            let near = |q: &[f64; 2]| (0..2).all(|k| (q[k] - p[k]).abs() < 1e-9 * (hi[k] - lo[k]));
            if vertices.last() != Some(&v) || !uv.last().is_some_and(near) {
                vertices.push(v);
                uv.push(p);
            }
        };
        for w in &walk {
            for (&v, &p) in w.vertices.iter().zip(&w.uv) {
                push(v, p);
            }
        }
        while vertices.len() > 1
            && vertices[0] == vertices[vertices.len() - 1]
            && (0..2).all(|k| (uv[0][k] - uv[uv.len() - 1][k]).abs() < 1e-9 * (hi[k] - lo[k]))
        {
            vertices.pop();
            uv.pop();
        }
        if vertices.len() < 3 {
            continue;
        }
        let mut a = area(&uv);
        if (a > 0.0) != outer {
            vertices.reverse();
            uv.reverse();
            a = -a;
        }
        rings.push(TrimLoop {
            vertices,
            uv,
            area: a,
        });
    }
    rings.sort_by(|a, b| b.area.total_cmp(&a.area));
    face.loops = Some(rings);
    Ok(face)
}
