//! Topology with identity — stage B of
//! [`docs/brep-boolean-v2-plan.md`](../../docs/brep-boolean-v2-plan.md).
//!
//! # What a [`Body`] cannot say
//!
//! A [`Body`] edge is a polyline of vertex indices between two surfaces. It
//! has no curve, no parameter range and no direction, and a face lists its
//! edges without saying in what order or which way round it walks them. Two
//! edges are the same only when their samples happen to be the same indices,
//! so every operation that needs the curve — a later boolean, a blend, a file
//! — recovers it from the samples, each in its own way.
//!
//! # What is here
//!
//! The boundary representation as STEP, OpenCASCADE and Parasolid have it:
//!
//! | | Holds |
//! |---|---|
//! | [`Vertex`] | a point, and how far its edges' ends may be from it |
//! | [`Edge`] | a [`Curve3d`], the parameter range it runs over, its two vertices |
//! | [`Coedge`] | one face's use of an edge: which way, and where it runs in that face's parameters |
//! | [`Loop`] | a closed chain of coedges |
//! | [`Face`] | a surface, which side is out, its loops |
//!
//! An edge is shared because two coedges name it. Nothing is welded, and
//! nothing is found again by position.
//!
//! # A body is a view of it
//!
//! [`Topo::from_body`] reads a [`Body`]: each edge gets the curve its two
//! surfaces meet in where that has a closed form, read from the surfaces and
//! not fitted to the samples, and a curve settled onto both surfaces where it
//! has none. [`Topo::to_body`] writes one back, sampling every edge once from
//! its curve at the tolerance asked for; both faces along it take those
//! points, so the result is closed at any tolerance.
//!
//! [`Topo::check`] is the structural validity check: two coedges to an edge,
//! running opposite ways; loops that close; vertices at the ends of their
//! edges' curves; edges on their faces; and each coedge's run in parameters on
//! its edge's curve.

use std::collections::HashMap;

use crate::nurbs::v3;
use crate::nurbs::V3;

use super::body::{circle_through, Body, Edge as BodyEdge, Face as BodyFace, TrimLoop};
use super::curve3d::Curve3d;
use super::intersect::{ssi, SsiResult};
use super::Surface;

/// A point that edges end at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub point: V3,
    /// The furthest any of its edges' curves ends from it.
    pub tolerance: f64,
}

/// A curve between two vertices, used by the faces along it.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub curve: Curve3d,
    /// The stretch of [`Self::curve`] the edge is, the first below the second.
    pub range: (f64, f64),
    /// The vertices at the start and the end of the range. The same one twice
    /// for an edge that closes on itself.
    pub ends: (usize, usize),
    /// The furthest the points the edge was read from were from its curve.
    pub tolerance: f64,
    /// The uses of this edge, indices into [`Topo::coedges`]. Two in a closed
    /// shell.
    pub coedges: Vec<usize>,
}

impl Edge {
    /// Whether the edge ends where it starts.
    pub fn is_closed(&self) -> bool {
        self.ends.0 == self.ends.1
    }

    /// Whether the edge is a single point: a pole of a sphere or the apex of
    /// a cone, which a loop walks in the face's parameters — all the way
    /// along one side of them — without moving. It has the one coedge, and a
    /// body has no edge for it.
    pub fn is_degenerate(&self) -> bool {
        matches!(self.curve, Curve3d::Point(_))
    }
}

/// Where a coedge runs in its face's parameters.
///
/// The run is the edge's curve seen on the surface, so it is not a second
/// curve that could disagree with the first: these are the parameters at some
/// of the curve's own, and a point between them is the curve's point there,
/// inverted on the surface beside them. What they add is the branch — which
/// turn of a surface that closes on itself the face is laid out on.
#[derive(Debug, Clone, PartialEq)]
pub struct Pcurve {
    /// A parameter of the edge's curve and the surface's `(u, v)` there, in
    /// rising order of the first, from one end of the edge's range to the
    /// other.
    pub at: Vec<(f64, [f64; 2])>,
}

impl Pcurve {
    /// The parameters about where the curve's `t` is, between those known.
    pub fn about(&self, t: f64) -> [f64; 2] {
        let Some(&(t0, first)) = self.at.first() else {
            return [0.0; 2];
        };
        if t <= t0 {
            return first;
        }
        for w in self.at.windows(2) {
            let ((a, p), (b, q)) = (w[0], w[1]);
            if t <= b {
                let f = if b > a { (t - a) / (b - a) } else { 0.0 };
                return [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f];
            }
        }
        self.at[self.at.len() - 1].1
    }

    /// The parameters stored for exactly `t`, if any are.
    fn known(&self, t: f64) -> Option<[f64; 2]> {
        let eps = 1e-12 * (1.0 + t.abs());
        self.at
            .iter()
            .find(|(s, _)| (s - t).abs() <= eps)
            .map(|&(_, uv)| uv)
    }
}

/// One face's use of an edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Coedge {
    pub edge: usize,
    /// Whether the loop walks the edge from the start of its range to the
    /// end.
    pub forward: bool,
    pub pcurve: Pcurve,
    /// The coedges after and before this one in its loop.
    pub next: usize,
    pub prev: usize,
    /// Its loop, an index into [`Topo::loops`].
    pub of: usize,
}

/// What a loop is to its face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopKind {
    /// The face is inside it.
    Outer,
    /// The face is outside it.
    Hole,
    /// It bounds no region of the parameters by itself: a rim of a face that
    /// goes right round its surface, which has the face on one side of it.
    Rim,
}

/// A closed chain of coedges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loop {
    pub first: usize,
    pub face: usize,
    pub kind: LoopKind,
}

/// A region of a surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub surface: usize,
    /// Whether the outside of the solid is against the surface's normal.
    pub flipped: bool,
    /// Indices into [`Topo::loops`].
    pub loops: Vec<usize>,
    /// The parameters the face lies within.
    pub u_range: (f64, f64),
    pub v_range: (f64, f64),
    /// Whether it goes right round its surface each way, with no seam.
    pub u_wraps: bool,
    pub v_wraps: bool,
    /// Whether the body it was read from stated this face's loops, and the
    /// body written back will. See [`BodyFace::loops`].
    pub stated: bool,
}

/// Faces joined through their edges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    pub faces: Vec<usize>,
    /// Every edge of it has two coedges, and no face is left open at a rim.
    pub closed: bool,
}

/// Why a [`Body`] could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopoError {
    /// An edge or loop names a vertex, an edge or a surface there is none of.
    Dangling {
        face: Option<usize>,
        edge: Option<usize>,
    },
    /// A loop of this face runs where no edge of the face does.
    LoopOffEdges { face: usize },
    /// A loop of this face walks part of an edge and not the rest.
    EdgePartlyWalked { face: usize, edge: usize },
    /// The pieces of a loop of this face do not join into closed chains.
    LoopOpen { face: usize },
}

impl std::fmt::Display for TopoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TopoError::Dangling { face, edge } => {
                write!(f, "a reference to nothing (face {face:?}, edge {edge:?})")
            }
            TopoError::LoopOffEdges { face } => {
                write!(f, "a loop of face {face} runs where none of its edges does")
            }
            TopoError::EdgePartlyWalked { face, edge } => {
                write!(f, "a loop of face {face} walks only part of edge {edge}")
            }
            TopoError::LoopOpen { face } => write!(f, "a loop of face {face} does not close"),
        }
    }
}

impl std::error::Error for TopoError {}

/// Something wrong with a [`Topo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopoDefect {
    /// An index that points at nothing.
    Dangling { coedge: usize },
    /// An edge with other than two coedges: one is an open boundary, three or
    /// more a junction no solid has.
    EdgeCoedges { edge: usize, coedges: usize },
    /// An edge both of whose faces walk it the same way, so that one of them
    /// faces inwards.
    EdgeSenses { edge: usize },
    /// `next` and `prev` disagree, or a loop's chain leaves the loop.
    ChainBroken { coedge: usize },
    /// A coedge ends at one vertex and the next starts at another.
    LoopOpen { coedge: usize },
    /// A coedge ends at one place in the face's parameters and the next
    /// starts at another place on the surface.
    LoopOpenInParameters { coedge: usize },
    /// A vertex further than the tolerance from the end of an edge's curve.
    VertexOffEdge { vertex: usize, edge: usize },
    /// An edge's curve further than the tolerance from a face's surface.
    EdgeOffFace { edge: usize, face: usize },
    /// A coedge whose parameters are of another place than its edge's curve.
    PcurveOffCurve { coedge: usize },
}

/// A boundary representation: see the [module documentation](self).
#[derive(Debug, Clone, PartialEq)]
pub struct Topo {
    surfaces: Vec<Surface>,
    vertices: Vec<Vertex>,
    edges: Vec<Edge>,
    coedges: Vec<Coedge>,
    loops: Vec<Loop>,
    faces: Vec<Face>,
}

// -- curves --------------------------------------------------------------------

/// A curve through a polyline and the parameter of each of its points.
struct Fit {
    curve: Curve3d,
    at: Vec<f64>,
}

/// The angle of `p` about a circle or an ellipse: the parameter
/// [`Curve3d::point`] takes.
fn angle_on(curve: &Curve3d, p: V3) -> Option<f64> {
    match curve {
        Curve3d::Circle {
            center,
            axis,
            x_dir,
            ..
        } => {
            let d = v3::sub(p, *center);
            let y = v3::cross(*axis, *x_dir);
            Some(v3::dot(d, y).atan2(v3::dot(d, *x_dir)))
        }
        Curve3d::Ellipse {
            center,
            x_dir,
            y_dir,
            a,
            b,
        } => {
            let d = v3::sub(p, *center);
            Some((v3::dot(d, *y_dir) / b).atan2(v3::dot(d, *x_dir) / a))
        }
        _ => None,
    }
}

/// The same curve run the other way: its parameter `t` is the old `-t`.
fn reversed(curve: &Curve3d) -> Curve3d {
    match curve {
        Curve3d::Line { origin, dir } => Curve3d::Line {
            origin: *origin,
            dir: v3::scale(*dir, -1.0),
        },
        Curve3d::Circle {
            center,
            axis,
            x_dir,
            radius,
        } => Curve3d::Circle {
            center: *center,
            axis: v3::scale(*axis, -1.0),
            x_dir: *x_dir,
            radius: *radius,
        },
        Curve3d::Ellipse {
            center,
            x_dir,
            y_dir,
            a,
            b,
        } => Curve3d::Ellipse {
            center: *center,
            x_dir: *x_dir,
            y_dir: v3::scale(*y_dir, -1.0),
            a: *a,
            b: *b,
        },
        other => other.clone(),
    }
}

/// The parameters of a polyline's points on a line, circle or ellipse they
/// lie on, with the curve turned to run the way the polyline does. `None`
/// where the points do not go steadily along it.
///
/// `points` repeats its first point last when `closed`.
fn along(curve: &Curve3d, points: &[V3], closed: bool) -> Option<Fit> {
    use std::f64::consts::{PI, TAU};
    let n = points.len();
    if n < 2 {
        return None;
    }
    let mut at: Vec<f64> = Vec::with_capacity(n);
    match curve {
        Curve3d::Line { origin, dir } => {
            if closed {
                return None;
            }
            at.extend(points.iter().map(|p| v3::dot(v3::sub(*p, *origin), *dir)));
        }
        Curve3d::Circle { .. } | Curve3d::Ellipse { .. } => {
            let mut t = angle_on(curve, points[0])?;
            at.push(t);
            let last = if closed { n - 1 } else { n };
            for p in &points[1..last] {
                let a = angle_on(curve, *p)?;
                let mut step = (a - t).rem_euclid(TAU);
                if step > PI {
                    step -= TAU;
                }
                // Each step the short way round; with the first one deciding
                // which way the polyline goes.
                if at.len() > 1 {
                    let going = at[1] - at[0];
                    if going > 0.0 && step < 0.0 {
                        step += TAU;
                    } else if going < 0.0 && step > 0.0 {
                        step -= TAU;
                    }
                }
                t += step;
                at.push(t);
            }
            if closed {
                if at.len() < 3 {
                    return None;
                }
                let going = at[1] - at[0];
                at.push(at[0] + TAU.copysign(going));
            }
        }
        _ => return None,
    }
    let rising = at.windows(2).all(|w| w[1] > w[0]);
    let falling = at.windows(2).all(|w| w[1] < w[0]);
    if !rising && !falling {
        return None;
    }
    if matches!(curve, Curve3d::Circle { .. } | Curve3d::Ellipse { .. })
        && (at[n - 1] - at[0]).abs() > TAU * (1.0 + 1e-12)
    {
        return None;
    }
    if rising {
        Some(Fit {
            curve: curve.clone(),
            at,
        })
    } else {
        Some(Fit {
            curve: reversed(curve),
            at: at.iter().map(|t| -t).collect(),
        })
    }
}

/// The curve of an edge between surfaces `a` and `b` whose samples are
/// `points` (the first repeated last when `closed`).
///
/// In order: the curve the two surfaces meet in, where that has a closed form
/// and the samples are within `tolerance` of it; a line or a circle the
/// samples are on to rounding; the curve the two surfaces meet in, found from
/// the samples and settled onto both; and the samples themselves.
fn fit(points: &[V3], closed: bool, a: &Surface, b: &Surface, tolerance: f64) -> Fit {
    let n = points.len();
    let size = points
        .iter()
        .fold(0.0f64, |m, p| m.max(v3::norm(*p)))
        .max(1.0);
    let exact = 1e-9 * size;

    // The surfaces first: a curve read from them is the curve, and one
    // fitted to samples is a description of where they were taken.
    let same = a == b;
    if !same && let SsiResult::Curves(curves) = ssi(a, b) {
        let mut best: Option<(f64, Fit)> = None;
        for c in &curves {
            if !matches!(
                c,
                Curve3d::Line { .. } | Curve3d::Circle { .. } | Curve3d::Ellipse { .. }
            ) {
                continue;
            }
            let off = points.iter().map(|p| c.distance(*p)).fold(0.0, f64::max);
            if off > tolerance.max(exact) || best.as_ref().is_some_and(|(d, _)| *d <= off) {
                continue;
            }
            if let Some(f) = along(c, points, closed) {
                best = Some((off, f));
            }
        }
        if let Some((_, f)) = best {
            return f;
        }
    }

    // Straight, to rounding.
    if !closed && v3::dist(points[0], points[n - 1]) > exact {
        let (p, q) = (points[0], points[n - 1]);
        if let Some(dir) = v3::normalize(v3::sub(q, p)) {
            let line = Curve3d::Line { origin: p, dir };
            let straight = points.iter().all(|x| line.distance(*x) <= exact);
            // And lying in both surfaces, which a chord of a curve in them
            // does not: its middle is off by its sag.
            let lies = points.windows(2).all(|w| {
                let m = v3::scale(v3::add(w[0], w[1]), 0.5);
                a.distance(m) <= exact && b.distance(m) <= exact
            });
            if straight
                && lies
                && let Some(f) = along(&line, points, false)
            {
                return f;
            }
        }
    }

    // A circle, to rounding.
    let unique = if closed { &points[..n - 1] } else { points };
    if let Some((centre, normal, radius, _)) = circle_through(unique) {
        let circle = super::curve3d::circle(centre, normal, radius);
        if let Some(f) = along(&circle, points, closed) {
            return f;
        }
    }

    // An ellipse, to rounding: a slanted cut's outline, kept between two
    // pieces of one plane, which the surfaces say nothing about.
    if let Some(ellipse) = ellipse_through(unique)
        && let Some(f) = along(&ellipse, points, closed)
    {
        return f;
    }

    // What the two surfaces meet in, which the samples say where to look for.
    let at: Vec<f64> = (0..n).map(|i| i as f64).collect();
    if !same
        && let Some(curve) = Curve3d::on_surfaces(a, b, unique, closed, tolerance.max(exact))
        && (0..n).all(|i| v3::dist(curve.point(i as f64), points[i]) <= tolerance.max(exact))
    {
        return Fit { curve, at };
    }
    Fit {
        curve: Curve3d::Sampled {
            points: unique.to_vec(),
            closed,
        },
        at,
    }
}

/// The ellipse a polyline's points all lie on, to rounding. `None` for fewer
/// than seven points — five fix a conic, and the rest are what say it is the
/// curve and not a fit — for points not in one plane, and for any other
/// conic.
pub(super) fn ellipse_through(pts: &[V3]) -> Option<Curve3d> {
    let n = pts.len();
    if n < 7 {
        return None;
    }
    // The plane, from the three points furthest apart of those tried.
    let o = pts[0];
    let far = |from: V3| {
        pts.iter()
            .copied()
            .max_by(|a, b| v3::dist(*a, from).total_cmp(&v3::dist(*b, from)))
    };
    let a = far(o)?;
    let x = v3::normalize(v3::sub(a, o))?;
    let off = |p: V3| {
        let d = v3::sub(p, o);
        v3::sub(d, v3::scale(x, v3::dot(d, x)))
    };
    let b = pts
        .iter()
        .copied()
        .max_by(|p, q| v3::norm(off(*p)).total_cmp(&v3::norm(off(*q))))?;
    let y = v3::normalize(off(b))?;
    let normal = v3::cross(x, y);
    let size = v3::dist(a, o).max(v3::norm(off(b)));
    let exact = 1e-9 * size.max(1.0);
    if pts
        .iter()
        .any(|p| v3::dot(v3::sub(*p, o), normal).abs() > exact)
    {
        return None;
    }
    // In the plane, scaled to about one across, so the conic's terms are of
    // a size.
    let flat: Vec<[f64; 2]> = pts
        .iter()
        .map(|p| {
            let d = v3::sub(*p, o);
            [v3::dot(d, x) / size, v3::dot(d, y) / size]
        })
        .collect();
    // The conic through five of them, spread along the polyline: the null
    // vector of their rows `[x², xy, y², x, y, 1]`.
    let mut m = [[0.0f64; 6]; 5];
    for (r, row) in m.iter_mut().enumerate() {
        let [px, py] = flat[r * (n - 1) / 4];
        *row = [px * px, px * py, py * py, px, py, 1.0];
    }
    let mut cols: [usize; 6] = [0, 1, 2, 3, 4, 5];
    for k in 0..5 {
        // The largest entry left, by row and column.
        let (mut best, mut at) = (0.0f64, (k, k));
        for (r, row) in m.iter().enumerate().skip(k) {
            for (c, value) in row.iter().enumerate().skip(k) {
                if value.abs() > best {
                    best = value.abs();
                    at = (r, c);
                }
            }
        }
        if best < 1e-12 {
            return None;
        }
        m.swap(k, at.0);
        for row in m.iter_mut() {
            row.swap(k, at.1);
        }
        cols.swap(k, at.1);
        for r in 0..5 {
            if r != k {
                let f = m[r][k] / m[k][k];
                for c in k..6 {
                    m[r][c] -= f * m[k][c];
                }
            }
        }
    }
    let mut q = [0.0f64; 6];
    q[cols[5]] = 1.0;
    for k in 0..5 {
        q[cols[k]] = -m[k][5] / m[k][k];
    }
    let [qa, qb, qc, qd, qe, qf] = q;
    let det = 4.0 * qa * qc - qb * qb;
    if det <= 1e-12 * (qa.abs() + qc.abs() + qb.abs()).powi(2) {
        return None;
    }
    // Its centre, where the gradient is nothing, and its axes.
    let cx = (qb * qe - 2.0 * qc * qd) / det;
    let cy = (qb * qd - 2.0 * qa * qe) / det;
    let level = -(qa * cx * cx + qb * cx * cy + qc * cy * cy + qd * cx + qe * cy + qf);
    // A conic is its terms up to a factor: the sign that makes it
    // `x'Mx = level` with `level` above nothing.
    let (qa, qb, qc, level) = if level < 0.0 {
        (-qa, -qb, -qc, -level)
    } else {
        (qa, qb, qc, level)
    };
    let mean = 0.5 * (qa + qc);
    let spread = (0.25 * (qa - qc) * (qa - qc) + 0.25 * qb * qb).sqrt();
    let (l1, l2) = (mean - spread, mean + spread);
    if level <= 0.0 || l1 <= 0.0 {
        return None;
    }
    // The long axis goes with the smaller of the two.
    let (ra, rb) = ((level / l1).sqrt(), (level / l2).sqrt());
    let turn = 0.5 * qb.atan2(qa - qc);
    // `turn` is the direction of the axis of `l2`; the other is square to it.
    let (sin, cos) = turn.sin_cos();
    let (long, short) = if (qa - qc).abs() + qb.abs() < 1e-14 * mean.abs() {
        ([1.0, 0.0], [0.0, 1.0])
    } else {
        ([-sin, cos], [-cos, -sin])
    };
    let lift = |d: [f64; 2]| v3::add(v3::scale(x, d[0]), v3::scale(y, d[1]));
    let ellipse = Curve3d::Ellipse {
        center: v3::add(o, v3::scale(lift([cx, cy]), size)),
        x_dir: lift(long),
        y_dir: lift(short),
        a: ra * size,
        b: rb * size,
    };
    pts.iter()
        .all(|p| ellipse.distance(*p) <= exact)
        .then_some(ellipse)
}

/// The parameters to sample an edge's curve at so that no chord is further
/// than `tolerance` from it, both ends of `range` among them.
fn samples(curve: &Curve3d, range: (f64, f64), tolerance: f64) -> Vec<f64> {
    use std::f64::consts::FRAC_PI_2;
    let (t0, t1) = range;
    let even = |n: usize| -> Vec<f64> {
        (0..=n)
            .map(|i| {
                if i == n {
                    t1
                } else {
                    t0 + (t1 - t0) * i as f64 / n as f64
                }
            })
            .collect()
    };
    match curve {
        Curve3d::Line { .. } | Curve3d::Point(_) => vec![t0, t1],
        Curve3d::Circle { .. } | Curve3d::Ellipse { .. } => {
            // Never a step of a quarter turn or more: a chord says which way
            // round it goes only while it is the short way.
            let least = (((t1 - t0) / FRAC_PI_2) + 1e-9).ceil().max(1.0) as usize + 1;
            let mut n = least;
            while n < 1 << 16 {
                let worst = (0..n)
                    .map(|i| {
                        let (p, q) = (
                            t0 + (t1 - t0) * i as f64 / n as f64,
                            t0 + (t1 - t0) * (i + 1) as f64 / n as f64,
                        );
                        let chord = v3::scale(v3::add(curve.point(p), curve.point(q)), 0.5);
                        v3::dist(curve.point(0.5 * (p + q)), chord)
                    })
                    .fold(0.0, f64::max);
                if worst <= tolerance {
                    break;
                }
                n *= 2;
            }
            even(n)
        }
        // Read from samples: the parameter counts them, and they were taken
        // to hold a tolerance already.
        Curve3d::Sampled { .. } | Curve3d::Spline { .. } | Curve3d::OnSurfaces { .. } => {
            let (lo, hi) = (t0.ceil() as i64, t1.floor() as i64);
            let mut out = vec![t0];
            for i in lo..=hi {
                let t = i as f64;
                if t > t0 && t < t1 {
                    out.push(t);
                }
            }
            out.push(t1);
            out
        }
    }
}

// -- parameters ----------------------------------------------------------------

fn signed_area(uv: &[[f64; 2]]) -> f64 {
    let n = uv.len();
    (0..n)
        .map(|i| {
            let (p, q) = (uv[i], uv[(i + 1) % n]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum::<f64>()
        * 0.5
}

/// `next` on the turn of the surface nearest `prev`.
fn beside(next: [f64; 2], prev: [f64; 2], closure: (Option<f64>, Option<f64>)) -> [f64; 2] {
    let fold = |x: f64, anchor: f64, period: Option<f64>| match period {
        Some(t) if t > 0.0 => x - t * ((x - anchor) / t).round(),
        _ => x,
    };
    [
        fold(next[0], prev[0], closure.0),
        fold(next[1], prev[1], closure.1),
    ]
}

/// The parameters of `p` on `s`, on the branch `guess` is on.
fn uv_near(s: &Surface, p: V3, guess: [f64; 2]) -> [f64; 2] {
    let anchor = (guess[0], guess[1]);
    let Some(at) = s.invert_beside(p, anchor) else {
        return guess;
    };
    let folded = beside([at.0, at.1], guess, s.period());
    let (u, v) = s.seam_near(p, (folded[0], folded[1]), anchor);
    if s.parameter_degenerate_at(p) {
        // At a pole the angle is anybody's, and the loop's own is the one
        // that keeps it in one piece.
        return match s {
            Surface::Nurbs(_) => guess,
            _ => [guess[0], v],
        };
    }
    [u, v]
}

fn kind_of(uv: &[[f64; 2]], surface: &Surface) -> LoopKind {
    let ring = TrimLoop {
        vertices: Vec::new(),
        uv: uv.to_vec(),
        area: signed_area(uv),
    };
    let wraps = ring.wraps(surface.closure());
    if wraps[0] || wraps[1] || ring.is_degenerate() {
        LoopKind::Rim
    } else if ring.area > 0.0 {
        LoopKind::Outer
    } else {
        LoopKind::Hole
    }
}

// -- reading a body --------------------------------------------------------------

/// An edge while its faces are being read: the body's vertices it runs
/// through, which say where a loop walks it.
struct Piece {
    poly: Vec<usize>,
    at: Vec<f64>,
    /// The surfaces the body's edge named, in its order.
    surfaces: (usize, usize),
    /// A point a loop turns round, and no edge of the body's.
    degenerate: bool,
}

/// From one vertex of a body to the next along an edge: the edges that step
/// is of, which step of each, and whether it is the way the edge runs.
type Steps = HashMap<(usize, usize), Vec<(usize, usize, bool)>>;

/// One run of a loop along a whole edge.
struct Use {
    edge: usize,
    forward: bool,
    /// The face's parameters at each vertex of the edge, in the loop's order.
    uv: Vec<[f64; 2]>,
}

impl Topo {
    /// Read a body.
    ///
    /// `tolerance` is how far the body's own points may be from a curve that
    /// is taken to be theirs: an edge between a plane and a cylinder whose
    /// samples are within it of the circle the two meet in is that circle.
    ///
    /// An edge of the body is split wherever another ends on it, so a vertex
    /// here is always the end of every edge through it.
    pub fn from_body(body: &Body, tolerance: f64) -> Result<Topo, TopoError> {
        let points = body.vertices();
        let surfaces = body.surfaces();
        let nv = points.len();

        // Where edges end: a vertex an open edge ends at, or one that more
        // than one edge passes through.
        let mut passes = vec![0u32; nv];
        let mut ends = vec![false; nv];
        for (ei, e) in body.edges().iter().enumerate() {
            let dangling = TopoError::Dangling {
                face: None,
                edge: Some(ei),
            };
            if e.vertices.iter().any(|&v| v >= nv)
                || e.surfaces.0 >= surfaces.len()
                || e.surfaces.1 >= surfaces.len()
            {
                return Err(dangling);
            }
            let n = e.vertices.len();
            if n < 2 {
                continue;
            }
            let closed = e.closed && e.vertices[0] == e.vertices[n - 1] && n >= 3;
            let unique = if closed {
                &e.vertices[..n - 1]
            } else {
                &e.vertices[..]
            };
            for &v in unique {
                passes[v] += 1;
            }
            if !closed {
                ends[e.vertices[0]] = true;
                ends[e.vertices[n - 1]] = true;
            }
        }
        let junction = |v: usize| ends[v] || passes[v] >= 2;

        let mut vertex_of: HashMap<usize, usize> = HashMap::new();
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut vertex = |v: usize, vertices: &mut Vec<Vertex>| -> usize {
            *vertex_of.entry(v).or_insert_with(|| {
                vertices.push(Vertex {
                    point: points[v],
                    tolerance: 0.0,
                });
                vertices.len() - 1
            })
        };

        let mut edges: Vec<Edge> = Vec::new();
        let mut pieces: Vec<Piece> = Vec::new();
        // The edges each of the body's became.
        let mut became: Vec<Vec<usize>> = vec![Vec::new(); body.edges().len()];
        for (ei, e) in body.edges().iter().enumerate() {
            let n = e.vertices.len();
            if n < 2 {
                continue;
            }
            let closed = e.closed && e.vertices[0] == e.vertices[n - 1] && n >= 3;
            // A ring starts where another edge meets it, if one does.
            let mut poly = e.vertices.clone();
            if closed
                && let Some(k) = (0..n - 1).find(|&k| junction(poly[k]))
                && k > 0
            {
                poly.pop();
                poly.rotate_left(k);
                poly.push(poly[0]);
            }
            let xyz: Vec<V3> = poly.iter().map(|&v| points[v]).collect();
            let fitted = fit(
                &xyz,
                closed,
                &surfaces[e.surfaces.0],
                &surfaces[e.surfaces.1],
                tolerance,
            );
            let off = (0..n)
                .map(|i| v3::dist(fitted.curve.point(fitted.at[i]), xyz[i]))
                .fold(0.0, f64::max);
            let mut cuts: Vec<usize> = vec![0];
            cuts.extend((1..n - 1).filter(|&i| junction(poly[i])));
            cuts.push(n - 1);
            for w in cuts.windows(2) {
                let (i, j) = (w[0], w[1]);
                let (a, b) = (
                    vertex(poly[i], &mut vertices),
                    vertex(poly[j], &mut vertices),
                );
                for (v, t, p) in [(a, fitted.at[i], xyz[i]), (b, fitted.at[j], xyz[j])] {
                    let d = v3::dist(fitted.curve.point(t), p);
                    vertices[v].tolerance = vertices[v].tolerance.max(d);
                }
                became[ei].push(edges.len());
                edges.push(Edge {
                    curve: fitted.curve.clone(),
                    range: (fitted.at[i], fitted.at[j]),
                    ends: (a, b),
                    tolerance: off,
                    coedges: Vec::new(),
                });
                pieces.push(Piece {
                    poly: poly[i..=j].to_vec(),
                    at: fitted.at[i..=j].to_vec(),
                    surfaces: e.surfaces,
                    degenerate: false,
                });
            }
        }

        let mut coedges: Vec<Coedge> = Vec::new();
        let mut loops: Vec<Loop> = Vec::new();
        let mut faces: Vec<Face> = Vec::new();
        for (fi, face) in body.faces().iter().enumerate() {
            if face.surface >= surfaces.len() || face.edges.iter().any(|&e| e >= became.len()) {
                return Err(TopoError::Dangling {
                    face: Some(fi),
                    edge: None,
                });
            }
            let surface = &surfaces[face.surface];
            let closure = surface.closure();
            let mut own: Vec<usize> = face
                .edges
                .iter()
                .flat_map(|&e| became[e].iter().copied())
                .collect();
            own.sort_unstable();
            own.dedup();
            // Every step a loop could take along one of the face's edges.
            let mut steps: Steps = HashMap::new();
            for &e in &own {
                for (j, w) in pieces[e].poly.windows(2).enumerate() {
                    steps.entry((w[0], w[1])).or_default().push((e, j, true));
                    steps.entry((w[1], w[0])).or_default().push((e, j, false));
                }
            }
            let mut walked: HashMap<(usize, bool), ()> = HashMap::new();
            let mut face_loops: Vec<usize> = Vec::new();
            for ring in body.face_loops(fi) {
                let n = ring.vertices.len();
                if n < 2 || ring.uv.len() != n || ring.vertices.iter().any(|&v| v >= nv) {
                    return Err(TopoError::Dangling {
                        face: Some(fi),
                        edge: None,
                    });
                }
                // Start at the end of an edge, so every run is a whole one.
                let Some(start) = (0..n).find(|&i| vertex_of.contains_key(&ring.vertices[i]))
                else {
                    return Err(TopoError::LoopOffEdges { face: fi });
                };
                // Runs along edges, and between them `None` for a stretch
                // along no edge: the way out to a hole and back that a ring
                // with its holes spliced in takes.
                let mut items: Vec<Option<Use>> = Vec::new();
                // The run being walked: its edge, direction, and the step
                // expected next.
                let mut run: Option<(usize, bool, usize)> = None;
                let mut at_uv = ring.uv[start];
                for k in 0..n {
                    let (i, j) = ((start + k) % n, (start + k + 1) % n);
                    let (a, b) = (ring.vertices[i], ring.vertices[j]);
                    let mut next_uv = beside(ring.uv[j], at_uv, closure);
                    if a == b {
                        // A step that stays at one point is as long as the
                        // ring says: a whole turn round a pole is a turn, and
                        // not the nothing it is the nearest turn to.
                        next_uv = [
                            at_uv[0] + ring.uv[j][0] - ring.uv[i][0],
                            at_uv[1] + ring.uv[j][1] - ring.uv[i][1],
                        ];
                        // The same point at other parameters: round a pole,
                        // where a whole side of the surface's parameters is
                        // one point. An edge with no length, as the face's
                        // loop has to walk it to close in parameters.
                        let turns = (next_uv[0] - at_uv[0]).abs() + (next_uv[1] - at_uv[1]).abs();
                        if run.is_none() && turns > 1e-9 {
                            match items.last_mut() {
                                Some(Some(u)) if pieces[u.edge].degenerate && u.forward => {
                                    u.uv.push(next_uv);
                                    let n = u.uv.len();
                                    pieces[u.edge].at = (0..n).map(|i| i as f64).collect();
                                    edges[u.edge].range.1 = (n - 1) as f64;
                                }
                                _ => {
                                    let v = match vertex_of.get(&a) {
                                        Some(&v) => v,
                                        None => {
                                            vertices.push(Vertex {
                                                point: points[a],
                                                tolerance: 0.0,
                                            });
                                            vertex_of.insert(a, vertices.len() - 1);
                                            vertices.len() - 1
                                        }
                                    };
                                    edges.push(Edge {
                                        curve: Curve3d::Point(points[a]),
                                        range: (0.0, 1.0),
                                        ends: (v, v),
                                        tolerance: 0.0,
                                        coedges: Vec::new(),
                                    });
                                    pieces.push(Piece {
                                        poly: vec![a, a],
                                        at: vec![0.0, 1.0],
                                        surfaces: (face.surface, face.surface),
                                        degenerate: true,
                                    });
                                    items.push(Some(Use {
                                        edge: edges.len() - 1,
                                        forward: true,
                                        uv: vec![at_uv, next_uv],
                                    }));
                                }
                            }
                        }
                        at_uv = next_uv;
                        continue;
                    }
                    let found = steps.get(&(a, b)).map(Vec::as_slice).unwrap_or(&[]);
                    let goes_on = run.and_then(|(e, forward, step)| {
                        found
                            .iter()
                            .any(|&(fe, fj, ff)| fe == e && ff == forward && fj == step)
                            .then_some((e, forward, step))
                    });
                    let begins = || {
                        found.iter().copied().find(|&(e, j, forward)| {
                            let first = if forward { 0 } else { pieces[e].poly.len() - 2 };
                            j == first && !walked.contains_key(&(e, forward))
                        })
                    };
                    if let Some((e, forward, step)) = goes_on {
                        if let Some(Some(u)) = items.last_mut() {
                            u.uv.push(next_uv);
                        }
                        let last = if forward { pieces[e].poly.len() - 2 } else { 0 };
                        run = (step != last)
                            .then(|| (e, forward, if forward { step + 1 } else { step - 1 }));
                    } else {
                        if let Some((e, _, _)) = run {
                            return Err(TopoError::EdgePartlyWalked { face: fi, edge: e });
                        }
                        match begins() {
                            Some((e, j, forward)) => {
                                walked.insert((e, forward), ());
                                items.push(Some(Use {
                                    edge: e,
                                    forward,
                                    uv: vec![at_uv, next_uv],
                                }));
                                let last = if forward { pieces[e].poly.len() - 2 } else { 0 };
                                run = (j != last)
                                    .then(|| (e, forward, if forward { j + 1 } else { j - 1 }));
                            }
                            None => {
                                if found.is_empty() {
                                    items.push(None);
                                } else {
                                    // Part of an edge, from its middle.
                                    return Err(TopoError::EdgePartlyWalked {
                                        face: fi,
                                        edge: found[0].0,
                                    });
                                }
                            }
                        }
                    }
                    at_uv = next_uv;
                }
                if let Some((e, _, _)) = run {
                    return Err(TopoError::EdgePartlyWalked { face: fi, edge: e });
                }

                // The runs between the stretches along no edge, and those
                // joined end to start into closed chains.
                let mut chains: Vec<Vec<Use>> = vec![Vec::new()];
                let spliced = items.iter().any(Option::is_none);
                for item in items {
                    match item {
                        Some(u) => chains.last_mut().unwrap().push(u),
                        None => chains.push(Vec::new()),
                    }
                }
                if spliced && chains.len() > 1 {
                    // The ring is a cycle: what follows the last gap runs on
                    // into what precedes the first.
                    let mut head = chains.remove(0);
                    chains.last_mut().unwrap().append(&mut head);
                }
                chains.retain(|c| !c.is_empty());
                let start_of = |u: &Use| {
                    let p = &pieces[u.edge].poly;
                    if u.forward {
                        p[0]
                    } else {
                        p[p.len() - 1]
                    }
                };
                let end_of = |u: &Use| {
                    let p = &pieces[u.edge].poly;
                    if u.forward {
                        p[p.len() - 1]
                    } else {
                        p[0]
                    }
                };
                let mut closed_chains: Vec<Vec<Use>> = Vec::new();
                while let Some(mut chain) = chains.pop() {
                    loop {
                        let (first, last) = (start_of(&chain[0]), end_of(&chain[chain.len() - 1]));
                        if first == last {
                            break;
                        }
                        let Some(k) = chains.iter().position(|c| start_of(&c[0]) == last) else {
                            return Err(TopoError::LoopOpen { face: fi });
                        };
                        let mut more = chains.remove(k);
                        chain.append(&mut more);
                    }
                    closed_chains.push(chain);
                }
                if closed_chains.is_empty() {
                    return Err(TopoError::LoopOffEdges { face: fi });
                }

                for chain in closed_chains {
                    let li = loops.len();
                    let base = coedges.len();
                    let count = chain.len();
                    let mut outline: Vec<[f64; 2]> = Vec::new();
                    for (k, u) in chain.into_iter().enumerate() {
                        outline.extend(&u.uv[..u.uv.len() - 1]);
                        let piece = &pieces[u.edge];
                        if u.uv.len() != piece.at.len() {
                            return Err(TopoError::EdgePartlyWalked {
                                face: fi,
                                edge: u.edge,
                            });
                        }
                        let mut at: Vec<(f64, [f64; 2])> = if u.forward {
                            piece.at.iter().copied().zip(u.uv).collect()
                        } else {
                            piece
                                .at
                                .iter()
                                .copied()
                                .zip(u.uv.into_iter().rev())
                                .collect()
                        };
                        at.dedup_by(|b, a| b.0 <= a.0);
                        edges[u.edge].coedges.push(base + k);
                        coedges.push(Coedge {
                            edge: u.edge,
                            forward: u.forward,
                            pcurve: Pcurve { at },
                            next: base + (k + 1) % count,
                            prev: base + (k + count - 1) % count,
                            of: li,
                        });
                    }
                    loops.push(Loop {
                        first: base,
                        face: faces.len(),
                        kind: kind_of(&outline, surface),
                    });
                    face_loops.push(li);
                }
            }
            faces.push(Face {
                surface: face.surface,
                flipped: face.flipped,
                loops: face_loops,
                u_range: face.u_range,
                v_range: face.v_range,
                u_wraps: face.u_wraps,
                v_wraps: face.v_wraps,
                stated: face.loops.is_some(),
            });
        }

        // The face on the surface the body's edge named first comes first.
        for (e, edge) in edges.iter_mut().enumerate() {
            let first = pieces[e].surfaces.0;
            let on = |c: usize| faces[loops[coedges[c].of].face].surface;
            if edge.coedges.len() == 2
                && on(edge.coedges[0]) != first
                && on(edge.coedges[1]) == first
            {
                edge.coedges.swap(0, 1);
            }
        }

        Ok(Topo {
            surfaces: surfaces.to_vec(),
            vertices,
            edges,
            coedges,
            loops,
            faces,
        })
    }
}

// -- reading it ------------------------------------------------------------------

impl Topo {
    pub fn surfaces(&self) -> &[Surface] {
        &self.surfaces
    }
    pub fn vertices(&self) -> &[Vertex] {
        &self.vertices
    }
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }
    pub fn coedges(&self) -> &[Coedge] {
        &self.coedges
    }
    pub fn loops(&self) -> &[Loop] {
        &self.loops
    }
    pub fn faces(&self) -> &[Face] {
        &self.faces
    }

    /// The coedges of a loop, in order. Stops after as many as there are
    /// coedges, so a chain that does not come back still ends.
    pub fn loop_coedges(&self, loop_index: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let Some(l) = self.loops.get(loop_index) else {
            return out;
        };
        let mut c = l.first;
        while c < self.coedges.len() && out.len() < self.coedges.len() {
            out.push(c);
            c = self.coedges[c].next;
            if c == l.first {
                break;
            }
        }
        out
    }

    /// The vertices a coedge starts and ends at, the way its loop walks it.
    pub fn coedge_ends(&self, coedge: usize) -> (usize, usize) {
        let c = &self.coedges[coedge];
        let (a, b) = self.edges[c.edge].ends;
        if c.forward {
            (a, b)
        } else {
            (b, a)
        }
    }

    /// The face a coedge is a use by.
    pub fn coedge_face(&self, coedge: usize) -> usize {
        self.loops[self.coedges[coedge].of].face
    }

    /// The faces along an edge, one for each use: the same face twice along a
    /// seam.
    pub fn edge_faces(&self, edge: usize) -> Vec<usize> {
        self.edges[edge]
            .coedges
            .iter()
            .map(|&c| self.coedge_face(c))
            .collect()
    }

    /// A coedge's place in its face's parameters where its edge's curve is
    /// at `t`.
    pub fn coedge_uv(&self, coedge: usize, t: f64) -> [f64; 2] {
        let c = &self.coedges[coedge];
        if let Some(uv) = c.pcurve.known(t) {
            return uv;
        }
        let surface = &self.surfaces[self.faces[self.coedge_face(coedge)].surface];
        uv_near(
            surface,
            self.edges[c.edge].curve.point(t),
            c.pcurve.about(t),
        )
    }

    /// The parameters of an edge's curve to sample it at for chords within
    /// `tolerance` of it, from one end of its range to the other.
    pub fn edge_samples(&self, edge: usize, tolerance: f64) -> Vec<f64> {
        let e = &self.edges[edge];
        samples(&e.curve, e.range, tolerance)
    }

    /// The largest tolerance any vertex or edge carries: how far apart the
    /// geometry this was read from is from the curves it was read as.
    pub fn looseness(&self) -> f64 {
        self.vertices
            .iter()
            .map(|v| v.tolerance)
            .chain(self.edges.iter().map(|e| e.tolerance))
            .fold(0.0, f64::max)
    }

    /// Faces grouped by the edges they share.
    pub fn shells(&self) -> Vec<Shell> {
        let n = self.faces.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn root(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        for e in 0..self.edges.len() {
            let f = self.edge_faces(e);
            for w in f.windows(2) {
                let (a, b) = (root(&mut parent, w[0]), root(&mut parent, w[1]));
                parent[a.max(b)] = a.min(b);
            }
        }
        let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
        for f in 0..n {
            let r = root(&mut parent, f);
            groups.entry(r).or_default().push(f);
        }
        let mut shells: Vec<Shell> = groups
            .into_values()
            .map(|faces| {
                let closed = faces.iter().all(|&f| {
                    let face = &self.faces[f];
                    let paired = face.loops.iter().all(|&l| {
                        self.loop_coedges(l).iter().all(|&c| {
                            let e = &self.edges[self.coedges[c].edge];
                            e.coedges.len() == 2 || e.is_degenerate()
                        })
                    });
                    paired && (!face.loops.is_empty() || self.closes_alone(f))
                });
                Shell { faces, closed }
            })
            .collect();
        shells.sort_by_key(|s| s.faces[0]);
        shells
    }

    /// Whether a face with no loops is closed by its surface: round one way,
    /// and round or drawn to a point at both ends the other. A ball is; a
    /// tube with nothing at its ends is not.
    fn closes_alone(&self, face: usize) -> bool {
        let f = &self.faces[face];
        let s = &self.surfaces[f.surface];
        let pole = |v: f64| {
            let (u0, u1) = f.u_range;
            let span = (u1 - u0).abs().max(1.0);
            v3::dist(s.point(u0, v), s.point(0.5 * (u0 + u1), v)) < span * 1e-9
        };
        f.u_wraps && (f.v_wraps || (pole(f.v_range.0) && pole(f.v_range.1)))
    }

    /// Everything wrong with it, at `tolerance`. Empty for a sound one.
    pub fn check(&self, tolerance: f64) -> Vec<TopoDefect> {
        let mut out = Vec::new();
        // References first: nothing below can be asked of a chain that
        // points at nothing.
        for (ci, c) in self.coedges.iter().enumerate() {
            let sound = c.edge < self.edges.len()
                && c.next < self.coedges.len()
                && c.prev < self.coedges.len()
                && c.of < self.loops.len()
                && self.loops[c.of].face < self.faces.len()
                && self.faces[self.loops[c.of].face].surface < self.surfaces.len()
                && self.edges[c.edge].ends.0 < self.vertices.len()
                && self.edges[c.edge].ends.1 < self.vertices.len();
            if !sound {
                out.push(TopoDefect::Dangling { coedge: ci });
            }
        }
        if !out.is_empty() {
            return out;
        }

        for (ci, c) in self.coedges.iter().enumerate() {
            let next = &self.coedges[c.next];
            if next.prev != ci || next.of != c.of {
                out.push(TopoDefect::ChainBroken { coedge: ci });
                continue;
            }
            if self.coedge_ends(ci).1 != self.coedge_ends(c.next).0 {
                out.push(TopoDefect::LoopOpen { coedge: ci });
            }
            // The same place on the surface, whichever turn of it each is
            // written on.
            let surface = &self.surfaces[self.faces[self.coedge_face(ci)].surface];
            let end = |c: &Coedge, last: bool| {
                let at = &c.pcurve.at;
                (!at.is_empty()).then(|| at[if last == c.forward { at.len() - 1 } else { 0 }].1)
            };
            if let (Some(p), Some(q)) = (end(c, true), end(next, false)) {
                let apart = v3::dist(surface.point(p[0], p[1]), surface.point(q[0], q[1]));
                if apart > tolerance * 2.0 {
                    out.push(TopoDefect::LoopOpenInParameters { coedge: ci });
                }
            }
        }

        for (ei, e) in self.edges.iter().enumerate() {
            if e.is_degenerate() {
                if e.coedges.len() != 1 {
                    out.push(TopoDefect::EdgeCoedges {
                        edge: ei,
                        coedges: e.coedges.len(),
                    });
                }
            } else if e.coedges.len() != 2 {
                out.push(TopoDefect::EdgeCoedges {
                    edge: ei,
                    coedges: e.coedges.len(),
                });
            } else {
                // Each loop has its face on its left seen from outside, so
                // two faces of one solid walk their edge opposite ways. A rim
                // is not turned either way by what it bounds, and is left out.
                let way = |c: usize| {
                    let co = &self.coedges[c];
                    let l = &self.loops[co.of];
                    (l.kind != LoopKind::Rim).then_some(co.forward != self.faces[l.face].flipped)
                };
                if let (Some(a), Some(b)) = (way(e.coedges[0]), way(e.coedges[1]))
                    && a == b
                {
                    out.push(TopoDefect::EdgeSenses { edge: ei });
                }
            }
            for (v, t) in [(e.ends.0, e.range.0), (e.ends.1, e.range.1)] {
                if v3::dist(self.vertices[v].point, e.curve.point(t)) > tolerance {
                    out.push(TopoDefect::VertexOffEdge {
                        vertex: v,
                        edge: ei,
                    });
                }
            }
            // Where the curve is known: everywhere on one with a form, and at
            // its samples on one without.
            let probes: Vec<f64> = match &e.curve {
                Curve3d::Line { .. } | Curve3d::Circle { .. } | Curve3d::Ellipse { .. } => (0..=4)
                    .map(|i| e.range.0 + (e.range.1 - e.range.0) * i as f64 / 4.0)
                    .collect(),
                _ => {
                    let all = samples(&e.curve, e.range, tolerance);
                    let stride = all.len().div_ceil(16).max(1);
                    all.into_iter().step_by(stride).collect()
                }
            };
            let points: Vec<V3> = probes.iter().map(|&t| e.curve.point(t)).collect();
            let mut faces = self.edge_faces(ei);
            faces.sort_unstable();
            faces.dedup();
            for f in faces {
                let s = &self.surfaces[self.faces[f].surface];
                if points.iter().any(|p| s.distance(*p) > tolerance) {
                    out.push(TopoDefect::EdgeOffFace { edge: ei, face: f });
                }
            }
            for &ci in &e.coedges {
                let s = &self.surfaces[self.faces[self.coedge_face(ci)].surface];
                let off = self.coedges[ci].pcurve.at.iter().any(|&(t, uv)| {
                    v3::dist(s.point(uv[0], uv[1]), e.curve.point(t)) > tolerance * 2.0
                });
                if off {
                    out.push(TopoDefect::PcurveOffCurve { coedge: ci });
                }
            }
        }
        out
    }

    /// Sound, and every shell closed.
    pub fn is_valid_solid(&self, tolerance: f64) -> bool {
        self.check(tolerance).is_empty() && self.shells().iter().all(|s| s.closed)
    }
}

// -- tolerances --------------------------------------------------------------------

/// The parameter of `p` on a line, circle or ellipse, on the turn nearest
/// `near`.
fn parameter_near(curve: &Curve3d, p: V3, near: f64) -> Option<f64> {
    use std::f64::consts::TAU;
    match curve {
        Curve3d::Line { origin, dir } => Some(v3::dot(v3::sub(p, *origin), *dir)),
        Curve3d::Circle { .. } | Curve3d::Ellipse { .. } => {
            let a = angle_on(curve, p)?;
            Some(a + TAU * ((near - a) / TAU).round())
        }
        _ => None,
    }
}

impl Topo {
    /// Moves every vertex to where its edges' curves meet, and each edge's
    /// range to end there. Returns [`Self::looseness`] afterwards.
    ///
    /// What a body read from a file needs. Its vertices are where the file
    /// put them, each a rounding or a modeller's tolerance from the curves
    /// its edges are read as here, and an operation held to a finer
    /// tolerance than that finds edges that do not reach their ends. The
    /// curves are exact — they are where the surfaces meet — so the vertex
    /// is what gives way.
    ///
    /// A vertex with an edge whose curve has no closed form stays: such a
    /// curve ends where its samples do.
    pub fn tighten(&mut self) -> f64 {
        let mut around: Vec<Vec<usize>> = vec![Vec::new(); self.vertices.len()];
        for (ei, e) in self.edges.iter().enumerate() {
            around[e.ends.0].push(ei);
            if e.ends.1 != e.ends.0 {
                around[e.ends.1].push(ei);
            }
        }
        for (v, edges) in around.iter().enumerate() {
            let mut curves: Vec<&Curve3d> = Vec::new();
            let mut formed = !edges.is_empty();
            for &e in edges {
                let c = &self.edges[e].curve;
                if matches!(c, Curve3d::Point(_)) {
                    continue;
                }
                formed &= matches!(
                    c,
                    Curve3d::Line { .. } | Curve3d::Circle { .. } | Curve3d::Ellipse { .. }
                );
                if !curves.contains(&c) {
                    curves.push(c);
                }
            }
            if !formed {
                continue;
            }
            let was = self.vertices[v].point;
            let off = |q: V3| curves.iter().map(|c| c.distance(q)).fold(0.0, f64::max);
            let start = off(was);
            let done = 1e-13 * (1.0 + v3::norm(was));
            if start <= done {
                continue;
            }
            // Onto each in turn, until on all.
            let mut q = was;
            for _ in 0..400 {
                for c in &curves {
                    q = c.project(q);
                }
                if off(q) <= done {
                    break;
                }
            }
            // No further than the curves were from it to begin with, several
            // times over: curves crossing at a slant meet further along.
            if off(q) < start && v3::dist(q, was) <= 64.0 * start {
                self.vertices[v].point = q;
            }
        }

        for ei in 0..self.edges.len() {
            let e = &self.edges[ei];
            let (p, q) = (self.vertices[e.ends.0].point, self.vertices[e.ends.1].point);
            let Some(t0) = parameter_near(&e.curve, p, e.range.0) else {
                continue;
            };
            let t1 = if e.is_closed() {
                t0 + (e.range.1 - e.range.0)
            } else {
                match parameter_near(&e.curve, q, e.range.1) {
                    Some(t) => t,
                    None => continue,
                }
            };
            if t1 <= t0 {
                continue;
            }
            let uses = e.coedges.clone();
            self.edges[ei].range = (t0, t1);
            self.edges[ei].tolerance = 0.0;
            for c in uses {
                let surface =
                    &self.surfaces[self.faces[self.loops[self.coedges[c].of].face].surface];
                let at = &self.coedges[c].pcurve.at;
                let (Some(first), Some(last)) = (at.first().copied(), at.last().copied()) else {
                    continue;
                };
                // Every one again from the curve: they were of the points
                // the body had, which the curve is not through.
                let curve = &self.edges[ei].curve;
                let mut now = vec![(t0, uv_near(surface, p, first.1))];
                now.extend(
                    at.iter()
                        .filter(|(t, _)| *t > t0 && *t < t1)
                        .map(|&(t, uv)| (t, uv_near(surface, curve.point(t), uv))),
                );
                now.push((t1, uv_near(surface, q, last.1)));
                self.coedges[c].pcurve.at = now;
            }
        }

        for v in &mut self.vertices {
            v.tolerance = 0.0;
        }
        for e in &self.edges {
            for (v, t) in [(e.ends.0, e.range.0), (e.ends.1, e.range.1)] {
                let d = v3::dist(self.vertices[v].point, e.curve.point(t));
                self.vertices[v].tolerance = self.vertices[v].tolerance.max(d);
            }
        }
        self.looseness()
    }
}

impl Body {
    /// How far the body's own points are from where it says they are: the
    /// furthest a vertex of an edge is from either surface the edge is
    /// between. The finest tolerance the body is a valid solid at.
    pub fn looseness(&self) -> f64 {
        let mut worst = 0.0f64;
        for e in self.edges() {
            let (Some(a), Some(b)) = (
                self.surfaces().get(e.surfaces.0),
                self.surfaces().get(e.surfaces.1),
            ) else {
                continue;
            };
            for &v in &e.vertices {
                if let Some(p) = self.vertices().get(v) {
                    worst = worst.max(a.distance(*p).abs()).max(b.distance(*p).abs());
                }
            }
        }
        worst
    }

    /// The same solid with its points where its surfaces say: every vertex
    /// where its edges' curves meet, and every edge sampled from its curve
    /// to `tolerance`.
    ///
    /// For a body that is a solid only to a coarser tolerance than the one
    /// wanted — read from a file written to a hundredth of a millimetre, say,
    /// and to be cut at a millionth. `None` where it needs nothing, is not a
    /// solid at any tolerance, or does not come out one at this.
    pub fn healed(&self, tolerance: f64) -> Option<Body> {
        let loose = self.looseness();
        if loose <= tolerance || !loose.is_finite() {
            return None;
        }
        // A point that far from two surfaces is further from where they
        // meet, by more the shallower they do.
        let within = loose * 4.0;
        if !self.is_valid_solid(within) {
            return None;
        }
        let mut topo = Topo::from_body(self, within).ok()?;
        topo.tighten();
        if !topo
            .check(tolerance.max(topo.looseness() * 1.0001))
            .is_empty()
        {
            return None;
        }
        let back = topo.to_body(tolerance);
        back.is_valid_solid(tolerance).then_some(back)
    }
}

// -- writing a body ----------------------------------------------------------------

impl Topo {
    /// The body this is, its edges sampled to `tolerance`.
    ///
    /// Each edge is sampled once from its curve and both faces along it take
    /// those points, so the body is closed whatever the tolerance. A straight
    /// edge is its two ends; a curve read from samples is sampled where they
    /// were.
    pub fn to_body(&self, tolerance: f64) -> Body {
        let mut vertices: Vec<V3> = self.vertices.iter().map(|v| v.point).collect();
        let mut sampled: Vec<(Vec<f64>, Vec<usize>)> = Vec::with_capacity(self.edges.len());
        let mut edges: Vec<BodyEdge> = Vec::with_capacity(self.edges.len());
        // Where each edge is among the body's: a point is not.
        let mut written: Vec<Option<usize>> = Vec::with_capacity(self.edges.len());
        for (ei, e) in self.edges.iter().enumerate() {
            if e.is_degenerate() {
                written.push(None);
                sampled.push((vec![e.range.0, e.range.1], vec![e.ends.0, e.ends.1]));
                continue;
            }
            written.push(Some(edges.len()));
            let at = samples(&e.curve, e.range, tolerance);
            let mut ids = Vec::with_capacity(at.len());
            for (i, &t) in at.iter().enumerate() {
                if i == 0 {
                    ids.push(e.ends.0);
                } else if i == at.len() - 1 {
                    ids.push(e.ends.1);
                } else {
                    vertices.push(e.curve.point(t));
                    ids.push(vertices.len() - 1);
                }
            }
            let on: Vec<usize> = self
                .edge_faces(ei)
                .iter()
                .map(|&f| self.faces[f].surface)
                .collect();
            edges.push(BodyEdge {
                surfaces: match on[..] {
                    [a, b, ..] => (a, b),
                    [a] => (a, a),
                    [] => (0, 0),
                },
                vertices: ids.clone(),
                closed: e.is_closed(),
            });
            sampled.push((at, ids));
        }

        let faces = self
            .faces
            .iter()
            .map(|face| {
                let mut used: Vec<usize> = Vec::new();
                let mut rings: Vec<TrimLoop> = Vec::new();
                for &l in &face.loops {
                    let mut ring = TrimLoop {
                        vertices: Vec::new(),
                        uv: Vec::new(),
                        area: 0.0,
                    };
                    for c in self.loop_coedges(l) {
                        let co = &self.coedges[c];
                        let Some(edge) = written[co.edge] else {
                            // Round a pole: the one vertex, at each of the
                            // parameters the loop has it at.
                            let at = &co.pcurve.at;
                            let turn = at.len().saturating_sub(1);
                            for k in 0..turn {
                                let i = if co.forward { k } else { turn - k };
                                ring.vertices.push(self.edges[co.edge].ends.0);
                                ring.uv.push(at[i].1);
                            }
                            continue;
                        };
                        used.push(edge);
                        let (at, ids) = &sampled[co.edge];
                        let n = at.len();
                        for k in 0..n - 1 {
                            let i = if co.forward { k } else { n - 1 - k };
                            ring.vertices.push(ids[i]);
                            ring.uv.push(self.coedge_uv(c, at[i]));
                        }
                    }
                    ring.area = signed_area(&ring.uv);
                    rings.push(ring);
                }
                BodyFace {
                    surface: face.surface,
                    edges: used,
                    flipped: face.flipped,
                    u_range: face.u_range,
                    v_range: face.v_range,
                    u_wraps: face.u_wraps,
                    v_wraps: face.v_wraps,
                    loops: face.stated.then_some(rings),
                }
            })
            .collect();
        Body::from_parts(self.surfaces.clone(), vertices, edges, faces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brep::BooleanOp;

    const TOL: f64 = 1e-4;

    fn volume(body: &Body, tolerance: f64) -> f64 {
        let mut b = body.clone();
        b.refine_edges(tolerance);
        let (mesh, report) = b.tessellate(tolerance);
        assert!(report.is_closed(), "open: {report:?}");
        assert_eq!(report.carried_through, 0, "{report:?}");
        let pos = &mesh.get_attribute("position").unwrap().array;
        let idx = mesh.index.as_ref().unwrap();
        let v = |i: u32| -> V3 {
            let o = i as usize * 3;
            [pos[o] as f64, pos[o + 1] as f64, pos[o + 2] as f64]
        };
        idx.chunks(3)
            .map(|t| {
                let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
                v3::dot(a, v3::cross(b, c)) / 6.0
            })
            .sum::<f64>()
            .abs()
    }

    fn sound(body: &Body) -> Topo {
        let topo = Topo::from_body(body, TOL).expect("reads");
        assert_eq!(topo.check(TOL), vec![], "defects");
        assert!(topo.shells().iter().all(|s| s.closed), "an open shell");
        topo
    }

    fn kinds(topo: &Topo) -> Vec<&'static str> {
        let mut k: Vec<&str> = topo.edges().iter().map(|e| e.curve.kind()).collect();
        k.sort_unstable();
        k
    }

    #[test]
    fn a_box_is_eight_vertices_twelve_lines_and_six_loops() {
        let topo = sound(&Body::cuboid([2.0, 3.0, 4.0]));
        assert_eq!(topo.vertices().len(), 8);
        assert_eq!(topo.edges().len(), 12);
        assert_eq!(topo.coedges().len(), 24);
        assert_eq!(topo.loops().len(), 6);
        assert_eq!(topo.faces().len(), 6);
        assert!(topo.edges().iter().all(|e| e.curve.kind() == "line"));
        assert!(topo.loops().iter().all(|l| l.kind == LoopKind::Outer));
        // Each edge as long as its range says.
        for e in topo.edges() {
            let (a, b) = (
                topo.vertices()[e.ends.0].point,
                topo.vertices()[e.ends.1].point,
            );
            assert!((v3::dist(a, b) - (e.range.1 - e.range.0)).abs() < 1e-12);
        }
        assert_eq!(topo.looseness(), 0.0);
    }

    #[test]
    fn a_cylinders_rims_are_circles_read_from_its_surfaces() {
        let body = Body::cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.5, 4.0);
        let topo = sound(&body);
        assert_eq!(topo.edges().len(), 2);
        assert_eq!(topo.vertices().len(), 2);
        for e in topo.edges() {
            let Curve3d::Circle { radius, .. } = e.curve else {
                panic!("{}", e.curve.kind());
            };
            assert!((radius - 1.5).abs() < 1e-12);
            assert!(e.is_closed());
            assert!((e.range.1 - e.range.0 - std::f64::consts::TAU).abs() < 1e-12);
        }
        // The wall is bounded by its two rims and has no seam.
        let wall = topo
            .faces()
            .iter()
            .find(|f| topo.surfaces()[f.surface].kind() == "cylinder")
            .unwrap();
        assert_eq!(wall.loops.len(), 2);
        assert!(wall
            .loops
            .iter()
            .all(|&l| topo.loops()[l].kind == LoopKind::Rim));
    }

    #[test]
    fn every_primitive_reads_and_writes_back_the_same_solid() {
        let solids = [
            ("box", Body::cuboid([2.0, 3.0, 4.0])),
            (
                "cylinder",
                Body::cylinder([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 0.7, 2.0),
            ),
            ("cone", Body::cone([0.0; 3], [0.0, 0.0, 1.0], 1.0, 2.0)),
            (
                "frustum",
                Body::frustum([0.0; 3], [1.0, 0.0, 0.0], 1.0, 0.4, 2.0),
            ),
            ("sphere", Body::sphere([0.0, 1.0, 0.0], 1.2)),
            ("torus", Body::torus([0.0; 3], [0.0, 0.0, 1.0], 2.0, 0.5)),
            (
                "plate",
                Body::plate_with_hole([4.0, 3.0, 1.0], 0.8).unwrap(),
            ),
        ];
        for (name, body) in solids {
            let topo = sound(&body);
            let back = topo.to_body(TOL);
            assert!(back.is_valid_solid(TOL), "{name}: {:?}", back.defects(TOL));
            assert_eq!(back.faces().len(), body.faces().len(), "{name}");
            let (was, is) = (volume(&body, TOL), volume(&back, TOL));
            assert!((was - is).abs() <= 1e-3 * was, "{name}: {was} became {is}");
            // And what was written reads as what was read.
            let again = sound(&back);
            assert_eq!(kinds(&again), kinds(&topo), "{name}");
            assert_eq!(again.vertices().len(), topo.vertices().len(), "{name}");
        }
    }

    #[test]
    fn an_edge_is_sampled_from_its_curve_at_the_tolerance_asked() {
        let body = Body::cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 1.0);
        let topo = sound(&body);
        let exact = std::f64::consts::PI;
        let mut last = f64::INFINITY;
        for tolerance in [1e-2, 1e-3, 1e-4, 1e-5] {
            let back = topo.to_body(tolerance);
            assert!(back.is_valid_solid(tolerance));
            // Every vertex of a rim on the circle itself, and chords within
            // the tolerance of it.
            for e in back.edges() {
                for w in e.vertices.windows(2) {
                    let (p, q) = (back.vertices()[w[0]], back.vertices()[w[1]]);
                    let m = v3::scale(v3::add(p, q), 0.5);
                    assert!((p[0].hypot(p[1]) - 1.0).abs() < 1e-12);
                    assert!(1.0 - m[0].hypot(m[1]) <= tolerance * 1.000001);
                }
            }
            let error = (volume(&back, tolerance) - exact).abs();
            assert!(error < last, "{tolerance}: {error} after {last}");
            last = error;
        }
    }

    #[test]
    fn a_drilled_plate_keeps_its_bore_as_circles_and_lines() {
        let plate = Body::cuboid([4.0, 4.0, 1.0]);
        let drill = Body::cylinder([0.0, 0.0, -2.0], [0.0, 0.0, 1.0], 0.75, 4.0);
        let cut = plate
            .boolean(&drill, BooleanOp::Difference, TOL)
            .expect("cuts");
        let topo = sound(&cut);
        let k = kinds(&topo);
        assert_eq!(k.iter().filter(|k| **k == "circle").count(), 2, "{k:?}");
        assert!(k.iter().all(|k| *k == "circle" || *k == "line"), "{k:?}");
        let back = topo.to_body(TOL);
        assert!(back.is_valid_solid(TOL), "{:?}", back.defects(TOL));
        let exact = 16.0 - std::f64::consts::PI * 0.75 * 0.75;
        assert!((volume(&back, TOL) - exact).abs() < 1e-3);
        // And it can be cut again.
        let slot = Body::cuboid([1.0, 6.0, 0.5]);
        let again = back
            .boolean(&slot, BooleanOp::Difference, TOL)
            .expect("cuts again");
        sound(&again);
    }

    #[test]
    fn a_slanted_cut_of_a_cylinder_is_an_ellipse() {
        let rod = Body::cylinder([0.0, 0.0, -3.0], [0.0, 0.0, 1.0], 1.0, 6.0);
        use crate::math::{Matrix4, Quaternion, Vector3};
        let block = Body::cuboid([8.0, 8.0, 4.0])
            .transform(&Matrix4::compose(
                Vector3::new(0.0, 0.0, 2.0),
                Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.5),
                Vector3::new(1.0, 1.0, 1.0),
            ))
            .unwrap();
        let cut = rod
            .boolean(&block, BooleanOp::Difference, TOL)
            .expect("cuts");
        let topo = sound(&cut);
        assert!(kinds(&topo).contains(&"ellipse"), "{:?}", kinds(&topo));
    }

    #[test]
    fn an_ellipse_is_found_from_points_on_it_alone() {
        let truth = Curve3d::Ellipse {
            center: [3.0, -2.0, 1.0],
            x_dir: v3::normalize([1.0, 1.0, 0.5]).unwrap(),
            y_dir: v3::normalize([-1.0, 1.0, 0.0]).unwrap(),
            a: 2.5,
            b: 0.75,
        };
        let pts: Vec<V3> = (0..24).map(|i| truth.point(i as f64 * 0.26)).collect();
        let Some(Curve3d::Ellipse { center, a, b, .. }) = ellipse_through(&pts) else {
            panic!("not found");
        };
        assert!(v3::dist(center, [3.0, -2.0, 1.0]) < 1e-9, "{center:?}");
        assert!((a - 2.5).abs() < 1e-9 && (b - 0.75).abs() < 1e-9, "{a} {b}");
        // And as an edge with nothing but one plane to go by.
        let normal = v3::cross(
            v3::normalize([1.0, 1.0, 0.5]).unwrap(),
            v3::normalize([-1.0, 1.0, 0.0]).unwrap(),
        );
        let plane = Surface::plane([3.0, -2.0, 1.0], normal);
        let f = fit(&pts, false, &plane, &plane, 1e-6);
        assert_eq!(f.curve.kind(), "ellipse");
        for (i, p) in pts.iter().enumerate() {
            assert!(v3::dist(f.curve.point(f.at[i]), *p) < 1e-9);
        }
        // Not of points off it: a sixteenth of the way to a circle.
        let bent: Vec<V3> = pts
            .iter()
            .enumerate()
            .map(|(i, p)| v3::add(*p, v3::scale(normal, 1e-6 * (i % 3) as f64)))
            .collect();
        assert!(ellipse_through(&bent).is_none());
        // Nor a parabola's.
        let parabola: Vec<V3> = (0..12)
            .map(|i| {
                let t = i as f64 * 0.2 - 1.0;
                [t, t * t, 0.0]
            })
            .collect();
        assert!(ellipse_through(&parabola).is_none());
    }

    /// The area of each face of a body's tessellation.
    fn face_areas(body: &Body, tolerance: f64) -> Vec<f64> {
        let mut b = body.clone();
        b.refine_edges(tolerance);
        let (mesh, _, of) = b.tessellate_faces(tolerance);
        let pos = &mesh.get_attribute("position").unwrap().array;
        let idx = mesh.index.as_ref().unwrap();
        let v = |i: u32| -> V3 {
            let o = i as usize * 3;
            [pos[o] as f64, pos[o + 1] as f64, pos[o + 2] as f64]
        };
        let mut out = vec![0.0; body.faces().len()];
        for (t, f) in idx.chunks(3).zip(&of) {
            let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
            out[*f as usize] += 0.5 * v3::norm(v3::cross(v3::sub(b, a), v3::sub(c, a)));
        }
        out
    }

    #[test]
    fn a_result_comes_back_face_for_face() {
        let tolerance = 1e-3;
        let block = Body::cuboid([3.0, 3.0, 3.0]);
        let mut wrong = Vec::new();
        let mut seen = 0;
        for i in 0..27 {
            let at = [i % 3, (i / 3) % 3, i / 9].map(|k| k as f64 * 0.5);
            let tools = [
                ("cylinder", Body::cylinder(at, [0.0, 0.0, 1.0], 1.0, 3.0)),
                (
                    "cylinder along x",
                    Body::cylinder(at, [1.0, 0.0, 0.0], 0.5, 2.0),
                ),
                ("cone", Body::cone(at, [0.0, 1.0, 0.0], 1.0, 2.0)),
                ("ball", Body::sphere(at, 1.0)),
            ];
            for (name, tool) in tools {
                for op in [
                    BooleanOp::Union,
                    BooleanOp::Intersection,
                    BooleanOp::Difference,
                ] {
                    let Ok(r) = block.boolean(&tool, op, tolerance) else {
                        continue;
                    };
                    if r.faces().is_empty() || !r.is_valid_solid(tolerance) {
                        continue;
                    }
                    let topo = match Topo::from_body(&r, tolerance) {
                        Ok(t) => t,
                        Err(e) => {
                            wrong.push(format!("{name} at {at:?} {op:?}: {e}"));
                            continue;
                        }
                    };
                    let defects = topo.check(tolerance);
                    if !defects.is_empty() {
                        wrong.push(format!("{name} at {at:?} {op:?}: {defects:?}"));
                        continue;
                    }
                    seen += 1;
                    let back = topo.to_body(tolerance);
                    let (was, is) = (face_areas(&r, tolerance), face_areas(&back, tolerance));
                    for (f, (a, b)) in was.iter().zip(&is).enumerate() {
                        if (a - b).abs() > 2e-2 * a.max(0.05) {
                            let say = |body: &Body| {
                                let face = &body.faces()[f];
                                format!(
                                    "{} stated {} wraps {} u {:?} v {:?} loops {:?}",
                                    body.surfaces()[face.surface].kind(),
                                    face.loops.is_some(),
                                    face.u_wraps,
                                    face.u_range,
                                    face.v_range,
                                    body.face_loops(f)
                                        .iter()
                                        .map(|l| (l.vertices.len(), l.area))
                                        .collect::<Vec<_>>()
                                )
                            };
                            wrong.push(format!(
                                "{name} at {at:?} {op:?}: face {f} area {a} became {b}\n   was {}\n   is  {}",
                                say(&r),
                                say(&back)
                            ));
                        }
                    }
                }
            }
        }
        assert!(seen > 100, "only {seen} results to look at");
        assert!(
            wrong.is_empty(),
            "{} of {seen}:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// A body with every vertex moved by up to `by`, the way a file written
    /// to that precision has them.
    fn loosened(body: &Body, by: f64) -> Body {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            (seed.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        let vertices = body
            .vertices()
            .iter()
            .map(|p| [p[0] + by * next(), p[1] + by * next(), p[2] + by * next()])
            .collect();
        Body::from_parts(
            body.surfaces().to_vec(),
            vertices,
            body.edges().to_vec(),
            body.faces().to_vec(),
        )
    }

    #[test]
    fn a_loose_body_is_tightened_onto_its_curves() {
        let fine = 1e-7;
        let plate = Body::cuboid([4.0, 4.0, 1.0]);
        let drill = Body::cylinder([0.5, 0.0, -2.0], [0.0, 0.0, 1.0], 0.75, 4.0);
        let exact = plate.boolean(&drill, BooleanOp::Difference, 1e-4).unwrap();
        let loose = loosened(&exact, 2e-4);
        assert!(loose.looseness() > 1e-5 && loose.looseness() < 2e-4);
        assert!(!loose.is_valid_solid(fine));

        // Read at its own tolerance, the corners are where three lines meet.
        let mut topo = Topo::from_body(&loose, loose.looseness() * 4.0).unwrap();
        assert!(topo.looseness() > 1e-5);
        let left = topo.tighten();
        assert!(left < 1e-12, "{left}");
        assert_eq!(topo.check(fine), vec![]);
        for v in topo.vertices() {
            let p = v.point;
            let corner = (p[0].abs() - 2.0).abs() < 1e-3 && (p[1].abs() - 2.0).abs() < 1e-3;
            if corner {
                let off =
                    (p[0].abs() - 2.0).abs() + (p[1].abs() - 2.0).abs() + (p[2].abs() - 0.5).abs();
                assert!(off < 1e-12, "{p:?}");
            }
        }

        let healed = loose.healed(fine).expect("heals");
        assert!(healed.is_valid_solid(fine), "{:?}", healed.defects(fine));
        assert!(healed.looseness() < 1e-12, "{}", healed.looseness());
        let volume_of = 16.0 - std::f64::consts::PI * 0.75 * 0.75;
        assert!((volume(&healed, 1e-4) - volume_of).abs() < 1e-3);
        // Nothing to do to one that is already as good as asked.
        assert!(exact.healed(1e-4).is_none());
    }

    #[test]
    fn a_loose_body_can_be_cut_at_a_fine_tolerance() {
        let fine = 1e-6;
        let plate = Body::cuboid([4.0, 4.0, 1.0]);
        let drill = Body::cylinder([0.5, 0.0, -2.0], [0.0, 0.0, 1.0], 0.75, 4.0);
        let exact = plate.boolean(&drill, BooleanOp::Difference, 1e-4).unwrap();
        let loose = loosened(&exact, 1e-4);
        assert!(!loose.is_valid_solid(fine));
        let slot = Body::cuboid([1.0, 6.0, 0.5])
            .translated([-1.25, 0.0, 0.25])
            .unwrap();
        let cut = loose
            .boolean(&slot, BooleanOp::Difference, fine)
            .expect("cut, though loose");
        assert!(cut.is_valid_solid(fine), "{:?}", cut.defects(fine));
        let volume_of = 16.0 - std::f64::consts::PI * 0.75 * 0.75 - 4.0 * 0.5;
        let got = volume(&cut, 1e-4);
        assert!((got - volume_of).abs() < 1e-3, "{got} for {volume_of}");
        // And the tool may be the loose one.
        let other = slot
            .boolean(&loose, BooleanOp::Intersection, fine)
            .expect("the other way");
        assert!(other.is_valid_solid(fine));
    }

    #[test]
    fn the_checker_sees_what_is_broken() {
        let mut topo = sound(&Body::cuboid([1.0, 1.0, 1.0]));
        // An edge loses one of its uses.
        let lost = topo.edges[0].coedges.pop().unwrap();
        assert!(topo.check(TOL).contains(&TopoDefect::EdgeCoedges {
            edge: 0,
            coedges: 1
        }));
        assert!(!topo.is_valid_solid(TOL));
        topo.edges[0].coedges.push(lost);
        assert_eq!(topo.check(TOL), vec![]);

        // A face turned inside out walks every edge the way its neighbour does.
        topo.faces[0].flipped = !topo.faces[0].flipped;
        let senses = topo
            .check(TOL)
            .iter()
            .filter(|d| matches!(d, TopoDefect::EdgeSenses { .. }))
            .count();
        assert_eq!(senses, 4);
        topo.faces[0].flipped = !topo.faces[0].flipped;

        // A vertex moved off its edges.
        topo.vertices[0].point[0] += 0.01;
        let off = topo.check(TOL);
        assert!(off
            .iter()
            .any(|d| matches!(d, TopoDefect::VertexOffEdge { vertex: 0, .. })));
        topo.vertices[0].point[0] -= 0.01;

        // A chain that skips a coedge.
        let next = topo.coedges[0].next;
        topo.coedges[0].next = topo.coedges[next].next;
        assert!(topo
            .check(TOL)
            .iter()
            .any(|d| matches!(d, TopoDefect::ChainBroken { .. })));
    }
}
