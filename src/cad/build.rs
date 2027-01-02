//! Exact solids from profiles: extruded, revolved, swept and lofted.
//!
//! A straight side of a profile makes a plane, a cylinder or a cone; an arc
//! makes a cylinder, a cone, a sphere or a torus; and a loft makes NURBS
//! surfaces. Nothing is approximated except where the edges' points are,
//! which is to the tolerance asked for.

use super::profile::{check_crossings, sample, Profile, Segment, SegmentShape};
use super::CadError;
use crate::brep::body::{Edge, Face, TrimLoop};
use crate::brep::{Body, Surface};
use crate::nurbs::{construct, v3, NurbsCurve, V3, V4};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// A plane in space with its own x and y: where a sketch is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub origin: V3,
    pub x: V3,
    pub y: V3,
}

impl Frame {
    /// Facing +z.
    pub const XY: Frame = Frame {
        origin: [0.0; 3],
        x: [1.0, 0.0, 0.0],
        y: [0.0, 1.0, 0.0],
    };
    /// Facing −y, z up.
    pub const XZ: Frame = Frame {
        origin: [0.0; 3],
        x: [1.0, 0.0, 0.0],
        y: [0.0, 0.0, 1.0],
    };
    /// Facing +x, z up.
    pub const YZ: Frame = Frame {
        origin: [0.0; 3],
        x: [0.0, 1.0, 0.0],
        y: [0.0, 0.0, 1.0],
    };

    /// Facing `normal`, its x as near `x_hint` as that allows.
    pub fn facing(origin: V3, normal: V3, x_hint: V3) -> Option<Frame> {
        let n = v3::normalize(normal)?;
        let flat = v3::sub(x_hint, v3::scale(n, v3::dot(x_hint, n)));
        let x = if v3::norm(flat) > 1e-9 * v3::norm(x_hint) {
            v3::normalize(flat)?
        } else {
            construct::perpendicular(n)
        };
        Some(Frame {
            origin,
            x,
            y: v3::cross(n, x),
        })
    }

    pub fn normal(&self) -> V3 {
        v3::cross(self.x, self.y)
    }

    /// The same plane moved along its normal.
    pub fn offset(&self, by: f64) -> Frame {
        Frame {
            origin: v3::add(self.origin, v3::scale(self.normal(), by)),
            ..*self
        }
    }

    pub fn point(&self, p: [f64; 2]) -> V3 {
        v3::add(self.origin, self.vector(p))
    }

    pub fn vector(&self, p: [f64; 2]) -> V3 {
        v3::add(v3::scale(self.x, p[0]), v3::scale(self.y, p[1]))
    }

    /// Where a point's foot on the plane is.
    pub fn place(&self, p: V3) -> [f64; 2] {
        let d = v3::sub(p, self.origin);
        [v3::dot(d, self.x), v3::dot(d, self.y)]
    }

    fn turned(&self, about: V3, axis: V3, angle: f64) -> Frame {
        Frame {
            origin: v3::add(about, turn(v3::sub(self.origin, about), axis, angle)),
            x: turn(self.x, axis, angle),
            y: turn(self.y, axis, angle),
        }
    }
}

/// `v` turned about a unit axis.
pub(super) fn turn(v: V3, axis: V3, angle: f64) -> V3 {
    let (s, c) = angle.sin_cos();
    let along = v3::scale(axis, v3::dot(axis, v) * (1.0 - c));
    v3::add(
        v3::add(v3::scale(v, c), v3::scale(v3::cross(axis, v), s)),
        along,
    )
}

/// What a face of a built solid came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FaceSource {
    /// The profile where it starts, and where it ends.
    Start,
    End,
    /// A side: which sketch curve, and which piece of the path or which
    /// contour's repeat of it.
    Side {
        curve: super::CurveId,
        piece: usize,
    },
}

/// A solid, and what each of its faces came from.
#[derive(Debug, Clone)]
pub struct Built {
    pub body: Body,
    pub faces: Vec<FaceSource>,
}

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// How many chords keep an arc within `tolerance`.
fn chords(radius: f64, sweep: f64, tolerance: f64) -> usize {
    let nominal = crate::brep::settings().rim_segments.max(3) as f64;
    let step = 2.0
        * (1.0 - tolerance / radius.max(tolerance))
            .clamp(-1.0, 1.0)
            .acos();
    let step = step.min(TAU / nominal).max(TAU / 8192.0);
    ((sweep.abs() / step).ceil() as usize).max(2)
}

/// The profile's outline carried one step along.
#[derive(Clone)]
enum Step {
    Straight(V3),
    Turn { about: V3, axis: V3, angle: f64 },
}

/// A solid under construction.
struct Maker {
    tolerance: f64,
    surfaces: Vec<Surface>,
    vertices: Vec<V3>,
    edges: Vec<Edge>,
    faces: Vec<Face>,
    sources: Vec<FaceSource>,
}

impl Maker {
    fn new(tolerance: f64) -> Result<Maker, CadError> {
        if !(tolerance > 0.0 && tolerance.is_finite()) {
            return fail("the tolerance is not a positive number");
        }
        Ok(Maker {
            tolerance,
            surfaces: Vec::new(),
            vertices: Vec::new(),
            edges: Vec::new(),
            faces: Vec::new(),
            sources: Vec::new(),
        })
    }

    fn vertex(&mut self, p: V3) -> usize {
        self.vertices.push(p);
        self.vertices.len() - 1
    }

    /// A face on `surface`, whose outside at `at` is towards `out`.
    fn face(&mut self, surface: Surface, at: V3, out: V3, source: FaceSource) -> usize {
        let normal = surface.invert(at).and_then(|(u, v)| surface.normal(u, v));
        let flipped = normal.is_some_and(|n| v3::dot(n, out) < 0.0);
        self.surfaces.push(surface);
        self.faces.push(Face {
            surface: self.surfaces.len() - 1,
            edges: Vec::new(),
            flipped,
            u_range: (0.0, 0.0),
            v_range: (0.0, 0.0),
            u_wraps: false,
            v_wraps: false,
            loops: None,
        });
        self.sources.push(source);
        self.faces.len() - 1
    }

    /// An edge between two faces.
    fn edge(&mut self, a: usize, b: usize, vertices: Vec<usize>) {
        let (sa, sb) = (self.faces[a].surface, self.faces[b].surface);
        let closed = vertices.len() > 2 && vertices.first() == vertices.last();
        self.edges.push(Edge {
            surfaces: (sa.min(sb), sa.max(sb)),
            vertices,
            closed,
        });
        let e = self.edges.len() - 1;
        self.faces[a].edges.push(e);
        self.faces[b].edges.push(e);
    }

    fn finish(mut self) -> Result<Built, CadError> {
        let probe = Body::from_parts(
            self.surfaces.clone(),
            self.vertices.clone(),
            self.edges.clone(),
            self.faces.clone(),
        );
        for (i, f) in self.faces.iter_mut().enumerate() {
            if !f.u_wraps && !f.v_wraps {
                state_loops(&probe, i, f)?;
            }
        }
        let body = Body::from_parts(self.surfaces, self.vertices, self.edges, self.faces);
        let defects = body.defects(self.tolerance);
        if let Some(d) = defects.first() {
            return fail(format!("the solid does not close: {d:?}"));
        }
        Ok(Built {
            body,
            faces: self.sources,
        })
    }
}

/// Works out where a face's edges run in its surface's parameters, and writes
/// that down for one on a curved surface.
pub(super) fn state_loops(probe: &Body, index: usize, face: &mut Face) -> Result<(), CadError> {
    let surface = &probe.surfaces()[face.surface];
    let mut loops = probe.face_loops(index);
    if !matches!(surface, Surface::Plane { .. }) {
        loops = loops
            .into_iter()
            .map(|l| through_poles(probe, surface, l))
            .collect();
    }
    if !loops.iter().any(|l| l.is_outer()) {
        return fail(format!("face {index} is bounded by nothing"));
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for c in loops.iter().flat_map(|l| &l.uv) {
        for k in 0..2 {
            lo[k] = lo[k].min(c[k]);
            hi[k] = hi[k].max(c[k]);
        }
    }
    face.u_range = (lo[0], hi[0]);
    face.v_range = (lo[1], hi[1]);
    if !matches!(surface, Surface::Plane { .. }) {
        face.loops = Some(loops);
    }
    Ok(())
}

/// A loop through a cone's apex or a sphere's pole, where `u` can be anything,
/// goes there at the `u` it arrives by and leaves at the one it leaves by.
/// The surfaces here put `u = 0` in the middle of such a face, so that the
/// rest of it is where [`Surface::invert`] says.
fn through_poles(body: &Body, surface: &Surface, l: TrimLoop) -> TrimLoop {
    let pole = |v: usize| {
        let p = body.vertices()[v];
        match surface {
            Surface::Cone { apex, .. } => v3::dist(p, *apex) < 1e-9 * (1.0 + v3::norm(p)),
            Surface::Sphere {
                center,
                axis,
                radius,
                ..
            } => v3::norm(v3::cross(v3::sub(p, *center), *axis)) < 1e-9 * radius,
            _ => false,
        }
    };
    let poles: Vec<bool> = l.vertices.iter().map(|&v| pole(v)).collect();
    if poles.iter().all(|&p| p) || !poles.contains(&true) {
        return l;
    }
    let n = poles.len();
    let u = |i: usize| {
        let p = body.vertices()[l.vertices[i]];
        surface.invert(p).map_or(l.uv[i][0], |q| q.0)
    };
    let mut vertices = Vec::new();
    let mut uv: Vec<[f64; 2]> = Vec::new();
    for i in 0..n {
        let v = l.uv[i][1];
        if poles[i] {
            let before = (1..n).map(|k| (i + n - k) % n).find(|&j| !poles[j]);
            let after = (1..n).map(|k| (i + k) % n).find(|&j| !poles[j]);
            for j in [before, after].into_iter().flatten() {
                vertices.push(l.vertices[i]);
                uv.push([u(j), v]);
            }
        } else {
            vertices.push(l.vertices[i]);
            uv.push([u(i), v]);
        }
    }
    let twice: f64 = (0..uv.len())
        .map(|i| {
            let (a, b) = (uv[i], uv[(i + 1) % uv.len()]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum();
    if twice < 0.0 {
        uv.reverse();
        vertices.reverse();
    }
    TrimLoop {
        vertices,
        uv,
        area: twice.abs() / 2.0,
    }
}

/// A segment's direction of travel at a share of the way along.
fn heading(s: &SegmentShape, t: f64) -> [f64; 2] {
    match *s {
        SegmentShape::Line { from, to } => {
            let d = [to[0] - from[0], to[1] - from[1]];
            let l = d[0].hypot(d[1]);
            [d[0] / l, d[1] / l]
        }
        SegmentShape::Arc { start, sweep, .. } => {
            let (s, c) = (start + sweep * t).sin_cos();
            [-s * sweep.signum(), c * sweep.signum()]
        }
    }
}

/// Out of the material: to the right of travel.
fn outward(s: &SegmentShape, t: f64) -> [f64; 2] {
    let h = heading(s, t);
    [h[1], -h[0]]
}

/// An outline moved `d` out of the material all round, its corners staying
/// corners. `None` where a side would be gone.
fn offset(contour: &[Segment], d: f64) -> Option<Vec<Segment>> {
    let moved = |s: &SegmentShape| -> Option<SegmentShape> {
        Some(match *s {
            SegmentShape::Line { from, to } => {
                let o = outward(s, 0.0);
                SegmentShape::Line {
                    from: [from[0] + o[0] * d, from[1] + o[1] * d],
                    to: [to[0] + o[0] * d, to[1] + o[1] * d],
                }
            }
            SegmentShape::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let radius = radius + d * sweep.signum();
                if radius <= 0.0 {
                    return None;
                }
                SegmentShape::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                }
            }
        })
    };
    let n = contour.len();
    let shapes: Vec<SegmentShape> = contour
        .iter()
        .map(|s| moved(&s.shape))
        .collect::<Option<_>>()?;
    if n == 1 {
        return Some(vec![Segment {
            curve: contour[0].curve,
            shape: shapes[0],
        }]);
    }
    // Where segment `i` now starts.
    let corners: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let before = (i + n - 1) % n;
            let (a, b) = (&contour[before].shape, &contour[i].shape);
            let (ha, hb) = (heading(a, 1.0), heading(b, 0.0));
            if (ha[0] * hb[1] - ha[1] * hb[0]).abs() < 1e-9 {
                // Smooth: both sides move the same way. Turning straight back
                // on itself, neither does.
                let at = shapes[i].at(0.0);
                return (ha[0] * hb[0] + ha[1] * hb[1] > 0.0).then_some(at);
            }
            meet(&shapes[before], &shapes[i], b.at(0.0))
        })
        .collect::<Option<_>>()?;
    (0..n)
        .map(|i| {
            let (p, q) = (corners[i], corners[(i + 1) % n]);
            let shape = match shapes[i] {
                SegmentShape::Line { .. } => {
                    let h = heading(&contour[i].shape, 0.0);
                    if (q[0] - p[0]) * h[0] + (q[1] - p[1]) * h[1] <= 0.0 {
                        return None;
                    }
                    SegmentShape::Line { from: p, to: q }
                }
                SegmentShape::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    let angle = |p: [f64; 2]| (p[1] - center[1]).atan2(p[0] - center[0]);
                    let near = |a: f64, to: f64| a - TAU * ((a - to) / TAU).round();
                    let s = near(angle(p), start);
                    let e = near(angle(q), start + sweep);
                    if (e - s) * sweep.signum() <= 0.0 {
                        return None;
                    }
                    SegmentShape::Arc {
                        center,
                        radius,
                        start: s,
                        sweep: e - s,
                    }
                }
            };
            Some(Segment {
                curve: contour[i].curve,
                shape,
            })
        })
        .collect()
}

/// Where the lines or circles two segments are part of cross, nearest `near`.
fn meet(a: &SegmentShape, b: &SegmentShape, near: [f64; 2]) -> Option<[f64; 2]> {
    use SegmentShape::{Arc, Line};
    let pick = |p: [[f64; 2]; 2]| {
        let d = |q: [f64; 2]| (q[0] - near[0]).hypot(q[1] - near[1]);
        if d(p[0]) <= d(p[1]) {
            p[0]
        } else {
            p[1]
        }
    };
    let line_arc = |p: [f64; 2], h: [f64; 2], c: [f64; 2], r: f64| {
        let along = (c[0] - p[0]) * h[0] + (c[1] - p[1]) * h[1];
        let foot = [p[0] + h[0] * along, p[1] + h[1] * along];
        let off = (foot[0] - c[0]).hypot(foot[1] - c[1]);
        let half = r * r - off * off;
        (half >= 0.0).then(|| {
            let k = half.sqrt();
            pick([
                [foot[0] + h[0] * k, foot[1] + h[1] * k],
                [foot[0] - h[0] * k, foot[1] - h[1] * k],
            ])
        })
    };
    match (*a, *b) {
        (Line { from: p, .. }, Line { from: q, .. }) => {
            let (h, k) = (heading(a, 0.0), heading(b, 0.0));
            let det = h[0] * k[1] - h[1] * k[0];
            let t = ((q[0] - p[0]) * k[1] - (q[1] - p[1]) * k[0]) / det;
            Some([p[0] + h[0] * t, p[1] + h[1] * t])
        }
        (Line { from, .. }, Arc { center, radius, .. }) => {
            line_arc(from, heading(a, 0.0), center, radius)
        }
        (Arc { center, radius, .. }, Line { from, .. }) => {
            line_arc(from, heading(b, 0.0), center, radius)
        }
        (
            Arc {
                center: c,
                radius: r,
                ..
            },
            Arc {
                center: e,
                radius: q,
                ..
            },
        ) => {
            let d = [e[0] - c[0], e[1] - c[1]];
            let l = d[0].hypot(d[1]);
            if l == 0.0 {
                return None;
            }
            // Both circles pass through the points where the line square to
            // the one through their centres crosses the first.
            let along = (l * l + r * r - q * q) / (2.0 * l);
            let u = [d[0] / l, d[1] / l];
            let on = [c[0] + u[0] * along, c[1] + u[1] * along];
            line_arc(on, [-u[1], u[0]], c, r)
        }
    }
}

/// The points of a segment short of its end, to `tolerance`.
fn run(s: &SegmentShape, tolerance: f64) -> Vec<[f64; 2]> {
    let n = match *s {
        SegmentShape::Line { .. } => 1,
        SegmentShape::Arc { radius, sweep, .. } => chords(radius, sweep, tolerance),
    };
    (0..n).map(|i| s.at(i as f64 / n as f64)).collect()
}

/// Raises a profile along its plane's normal, from `from` to `to`. A positive
/// `draft` (radians) leans every side in as it goes up from the plane.
pub fn extrude(
    profile: &Profile,
    frame: &Frame,
    from: f64,
    to: f64,
    draft: f64,
    tolerance: f64,
) -> Result<Built, CadError> {
    if !(from.is_finite() && to.is_finite()) || (to - from).abs() <= tolerance {
        return fail("an extrusion needs a height");
    }
    if draft.is_nan() || draft.abs() >= FRAC_PI_2 - 1e-6 {
        return fail("a draft angle is less than a right angle");
    }
    let (lo, hi) = (from.min(to), from.max(to));
    let lean = -draft.tan();
    // The profile at each end, and what each corner passes through between.
    let at = |h: f64| -> Result<Vec<Vec<Segment>>, CadError> {
        let c: Option<Vec<_>> = profile
            .contours()
            .map(|c| {
                if draft == 0.0 {
                    Some(c.clone())
                } else {
                    offset(c, h * lean)
                }
            })
            .collect();
        c.ok_or_else(|| CadError(format!("the draft closes a side up before height {h}")))
    };
    let (bottom, top) = (at(lo)?, at(hi)?);
    if draft != 0.0 {
        for end in [&bottom, &top] {
            let outlines: Vec<_> = end.iter().map(|c| sample(c)).collect();
            check_crossings(&outlines)
                .map_err(|_| CadError("the draft makes the sides cross".into()))?;
        }
    }
    let up = frame.normal();
    let (f0, f1) = (frame.offset(lo), frame.offset(hi));
    let mut m = Maker::new(tolerance)?;
    let place = f0.point(bottom[0][0].shape.at(0.0));
    let start = m.face(
        Surface::plane(f0.origin, v3::scale(up, -1.0)).with_x_dir(frame.x),
        place,
        v3::scale(up, -1.0),
        FaceSource::Start,
    );
    let end = m.face(
        Surface::plane(f1.origin, up).with_x_dir(frame.x),
        f1.point(top[0][0].shape.at(0.0)),
        up,
        FaceSource::End,
    );

    for (c, (b, t)) in bottom.iter().zip(&top).enumerate() {
        let n = b.len();
        let mut sides = Vec::with_capacity(n);
        for (sb, st) in b.iter().zip(t) {
            let (p, q) = (f0.point(sb.shape.at(0.5)), f1.point(st.shape.at(0.5)));
            let surface = match (sb.shape, st.shape) {
                (SegmentShape::Line { from, to }, _) => {
                    let along = v3::sub(f0.point(to), f0.point(from));
                    Surface::plane(p, v3::cross(along, v3::sub(q, p))).with_x_dir(along)
                }
                (
                    SegmentShape::Arc { center, radius, .. },
                    SegmentShape::Arc { radius: other, .. },
                ) => side_round(f0.point(center), up, radius, other, hi - lo)
                    // `u` starts opposite the face, so that it never crosses
                    // where the angle jumps, short of a whole turn.
                    .with_x_dir(v3::sub(p, f0.point(center))),
                _ => return fail("the draft changes a side's shape"),
            };
            let out = f0.vector(outward(&sb.shape, 0.5));
            let source = FaceSource::Side {
                curve: sb.curve,
                piece: c,
            };
            sides.push(m.face(surface, p, out, source));
        }

        // The rims, sharing their corners with the uprights.
        let mut rims: Vec<Vec<Vec<usize>>> = Vec::new();
        for (contour, f) in [(b, &f0), (t, &f1)] {
            // As many points at the top as at the bottom.
            let runs: Vec<Vec<usize>> = contour
                .iter()
                .map(|s| {
                    run(&s.shape, tolerance)
                        .into_iter()
                        .map(|p| m.vertex(f.point(p)))
                        .collect()
                })
                .collect();
            rims.push(runs);
        }
        for i in 0..n {
            for (r, cap) in [(0, start), (1, end)] {
                let mut v = rims[r][i].clone();
                v.push(rims[r][(i + 1) % n][0]);
                m.edge(sides[i], cap, v);
            }
            if n == 1 {
                let height = |m: &Maker, r: usize| {
                    let s = &m.surfaces[m.faces[sides[0]].surface];
                    s.invert(m.vertices[rims[r][0][0]]).map_or(0.0, |p| p.1)
                };
                let (a, z) = (height(&m, 0), height(&m, 1));
                let f = &mut m.faces[sides[0]];
                f.u_range = (-PI, PI);
                f.v_range = (a.min(z), a.max(z));
                f.u_wraps = true;
                continue;
            }
            let before = (i + n - 1) % n;
            let mut upright = vec![rims[0][i][0]];
            // Leaning sides, one of them round, meet in a curve unless they
            // run smoothly into each other.
            let round = |s: &Segment| matches!(s.shape, SegmentShape::Arc { .. });
            if draft != 0.0 && (round(&b[i]) || round(&b[before])) {
                let (ha, hb) = (heading(&b[before].shape, 1.0), heading(&b[i].shape, 0.0));
                if (ha[0] * hb[1] - ha[1] * hb[0]).abs() >= 1e-9 {
                    let contour = profile.contours().nth(c).unwrap();
                    let corner = |k: f64| -> Result<V3, CadError> {
                        let h = lo + (hi - lo) * k;
                        let o = offset(contour, h * lean)
                            .ok_or_else(|| CadError("the draft closes a side up".into()))?;
                        Ok(frame.offset(h).point(o[i].shape.at(0.0)))
                    };
                    for p in curve_points(&corner, tolerance)? {
                        let v = m.vertex(p);
                        upright.push(v);
                    }
                }
            }
            upright.push(rims[1][i][0]);
            m.edge(sides[before], sides[i], upright);
        }
    }
    m.finish()
}

/// Points between 0 and 1 of a curve, as many as keep its chords within
/// `tolerance`.
pub(super) fn curve_points(
    at: &dyn Fn(f64) -> Result<V3, CadError>,
    tolerance: f64,
) -> Result<Vec<V3>, CadError> {
    let mut n = 2usize;
    loop {
        let p: Vec<V3> = (0..=2 * n)
            .map(|i| at(i as f64 / (2 * n) as f64))
            .collect::<Result<_, _>>()?;
        let worst = (0..n)
            .map(|i| {
                v3::dist(
                    p[2 * i + 1],
                    v3::scale(v3::add(p[2 * i], p[2 * i + 2]), 0.5),
                )
            })
            .fold(0.0, f64::max);
        if worst <= tolerance || n >= 2048 {
            return Ok((1..n).map(|i| p[2 * i]).collect());
        }
        n *= 2;
    }
}

/// The cylinder or cone about `axis` through a circle at `center` and another
/// `height` further along.
pub(super) fn side_round(center: V3, axis: V3, r0: f64, r1: f64, height: f64) -> Surface {
    if (r1 - r0).abs() <= 1e-12 * r0.max(r1) {
        return Surface::cylinder(center, axis, r0);
    }
    // The apex is where the radius runs out.
    let apex = v3::add(center, v3::scale(axis, height * r0 / (r0 - r1)));
    let dir = if r1 > r0 { axis } else { v3::scale(axis, -1.0) };
    Surface::cone(apex, dir, ((r1 - r0).abs() / height).atan())
}

/// Turns a profile about a line in its plane, through `about` (in the
/// profile's own coordinates) along `along`, by `angle` radians.
///
/// The profile must lie on one side of the line; it may touch it.
pub fn revolve(
    profile: &Profile,
    frame: &Frame,
    about: [f64; 2],
    along: [f64; 2],
    angle: f64,
    tolerance: f64,
) -> Result<Built, CadError> {
    let l = along[0].hypot(along[1]);
    if !(l > 0.0 && l.is_finite()) {
        return fail("the axis has no direction");
    }
    if !angle.is_finite() || angle == 0.0 || angle.abs() > TAU + 1e-9 {
        return fail("a solid turns by more than nothing and at most a whole turn");
    }
    let axis = v3::scale(frame.vector(along), 1.0 / l);
    let whole = angle.abs() >= TAU - 1e-9;
    let step = Step::Turn {
        about: frame.point(about),
        axis,
        angle: if whole { TAU } else { angle },
    };
    carry(profile, frame, &[step], whole, tolerance)
}

/// A line to sweep a profile along: straight runs and circular bends, each
/// running smoothly into the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    start: V3,
    pieces: Vec<PathPiece>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathPiece {
    Straight(V3),
    /// About the line through `about` along the unit vector `axis`.
    Bend {
        about: V3,
        axis: V3,
        angle: f64,
    },
}

impl Path {
    /// Through `points` in straight runs, each corner rounded to `radius`.
    pub fn bent(points: &[V3], radius: f64) -> Result<Path, CadError> {
        let bad = || CadError("a path needs two or more different points".into());
        if points.len() < 2 {
            return Err(bad());
        }
        let dirs: Vec<(V3, f64)> = points
            .windows(2)
            .map(|w| {
                let d = v3::sub(w[1], w[0]);
                Some((v3::normalize(d)?, v3::norm(d)))
            })
            .collect::<Option<_>>()
            .ok_or_else(bad)?;
        let mut pieces = Vec::new();
        let mut at = points[0];
        let mut used = 0.0;
        for (i, &(d, length)) in dirs.iter().enumerate() {
            let turn = dirs.get(i + 1).map(|&(e, _)| {
                let across = v3::cross(d, e);
                (across, v3::norm(across).atan2(v3::dot(d, e)))
            });
            let bend = turn.filter(|t| t.1 > 1e-9);
            let cut = bend.map_or(0.0, |(_, a)| radius * (a / 2.0).tan());
            let straight = length - used - cut;
            if bend.is_some() && (radius.is_nan() || radius <= 0.0) {
                return fail("a path with corners needs a bend radius");
            }
            if straight.is_nan() || straight < -1e-9 * length {
                return fail(format!(
                    "the bends leave no room between points {i} and {}",
                    i + 1
                ));
            }
            if straight > 1e-9 * length {
                pieces.push(PathPiece::Straight(v3::scale(d, straight)));
                at = v3::add(at, v3::scale(d, straight));
            }
            used = 0.0;
            if let Some((across, angle)) = bend {
                let axis = v3::normalize(across)
                    .ok_or_else(|| CadError("the path turns straight back".into()))?;
                let about = v3::add(at, v3::scale(v3::cross(axis, d), radius));
                pieces.push(PathPiece::Bend { about, axis, angle });
                at = v3::add(about, self::turn(v3::sub(at, about), axis, angle));
                used = cut;
            }
        }
        Ok(Path {
            start: points[0],
            pieces,
        })
    }

    pub fn start(&self) -> V3 {
        self.start
    }

    pub fn pieces(&self) -> &[PathPiece] {
        &self.pieces
    }

    /// The way it sets off.
    pub fn heading(&self) -> V3 {
        match self.pieces[0] {
            PathPiece::Straight(d) => v3::normalize(d).unwrap_or([0.0, 0.0, 1.0]),
            PathPiece::Bend { about, axis, angle } => {
                let r = v3::sub(self.start, about);
                v3::normalize(v3::scale(v3::cross(axis, r), angle.signum()))
                    .unwrap_or([0.0, 0.0, 1.0])
            }
        }
    }
}

/// Carries a profile along a path, square to it all the way. The profile's
/// origin runs on the path, its x starting as near `x_hint` as it can.
pub fn sweep(
    profile: &Profile,
    path: &Path,
    x_hint: V3,
    tolerance: f64,
) -> Result<Built, CadError> {
    let frame = Frame::facing(path.start, path.heading(), x_hint)
        .ok_or_else(|| CadError("the path has no direction".into()))?;
    let steps: Vec<Step> = path
        .pieces
        .iter()
        .map(|p| match *p {
            PathPiece::Straight(d) => Step::Straight(d),
            PathPiece::Bend { about, axis, angle } => Step::Turn { about, axis, angle },
        })
        .collect();
    let built = carry(profile, &frame, &steps, false, tolerance)?;
    if steps.len() > 1 {
        check_apart(
            &built.body,
            tolerance,
            "the path brings the solid into itself",
        )?;
    }
    Ok(built)
}

/// Declines a solid that does not close, or one of whose faces runs through
/// another by more than a thousandth or so of its size: a finer look costs
/// far more than making the solid did.
pub(super) fn check_apart(body: &Body, tolerance: f64, why: &str) -> Result<(), CadError> {
    use crate::exact_csg::{arrangement::tri_tri_segment, bvh::Bvh};
    let tolerance = tolerance.max(2e-4 * super::reshape::size_of(body.vertices()));
    let (mesh, report, face) = body.tessellate_faces(tolerance);
    if !report.is_closed() || report.carried_through > 0 {
        return fail("the solid does not close");
    }
    let (Some(pos), Some(index)) = (mesh.get_attribute("position"), mesh.index.as_ref()) else {
        return fail("the solid has no surface");
    };
    let corners = index.as_chunks::<3>().0;
    let at = |i: u32| [0, 1, 2].map(|k| pos.array[i as usize * 3 + k] as f64);
    let tris: Vec<[V3; 3]> = corners.iter().map(|t| t.map(at)).collect();
    let bvh = Bvh::build(&tris);
    let mut near = Vec::new();
    for (i, t) in tris.iter().enumerate() {
        let bound =
            |f: fn(f64, f64) -> f64| -> V3 { [0, 1, 2].map(|k| f(f(t[0][k], t[1][k]), t[2][k])) };
        near.clear();
        bvh.overlaps((bound(f64::min), bound(f64::max)), &mut near);
        // Triangles of one face are apart on its surface, however thin; only
        // rounding brings them together.
        for &j in near.iter().filter(|&&j| j > i && face[j] != face[i]) {
            if corners[j].iter().any(|c| corners[i].contains(c)) {
                continue;
            }
            if let Some((p, q)) = tri_tri_segment(t, &tris[j])
                && v3::dist(p, q) > 4.0 * tolerance
                && pierced(t, &tris[j]).min(pierced(&tris[j], t)) > 4.0 * tolerance
            {
                return fail(why);
            }
        }
    }
    Ok(())
}

/// How far a triangle reaches through another's plane, on the side it reaches
/// less far. Faces that touch along a smooth edge graze by about the
/// tolerance; ones that cross go well through.
fn pierced(a: &[V3; 3], b: &[V3; 3]) -> f64 {
    let Some(n) = v3::normalize(v3::cross(v3::sub(b[1], b[0]), v3::sub(b[2], b[0]))) else {
        return 0.0;
    };
    let d = a.map(|p| v3::dot(v3::sub(p, b[0]), n));
    let over = d.iter().copied().fold(0.0, f64::max);
    let under = d.iter().copied().fold(0.0, f64::min);
    over.min(-under)
}

/// The surface a segment makes as it turns, or `None` where it stays put.
fn turned(
    shape: &SegmentShape,
    frame: &Frame,
    about: V3,
    axis: V3,
    mid: V3,
    size: f64,
) -> Result<Option<Surface>, CadError> {
    // Along the axis, and out from it.
    let split = |p: V3| {
        let d = v3::sub(p, about);
        let z = v3::dot(d, axis);
        (z, v3::sub(d, v3::scale(axis, z)))
    };
    let on = |z: f64| v3::add(about, v3::scale(axis, z));
    let eps = 1e-9 * size;
    let (_, towards) = split(mid);
    let out = v3::normalize(towards);
    let surface = match *shape {
        SegmentShape::Line { from, to } => {
            let ((za, a), (zb, b)) = (split(frame.point(from)), split(frame.point(to)));
            let (ra, rb) = (v3::norm(a), v3::norm(b));
            if ra <= eps && rb <= eps {
                return Ok(None);
            }
            if (za - zb).abs() <= eps {
                Surface::plane(on(za), axis)
            } else if (ra - rb).abs() <= eps {
                Surface::cylinder(on(za), axis, (ra + rb) / 2.0)
            } else {
                let (lo, hi) = if za < zb {
                    ((za, ra), (zb, rb))
                } else {
                    ((zb, rb), (za, ra))
                };
                side_round(on(lo.0), axis, lo.1, hi.1, hi.0 - lo.0)
            }
        }
        SegmentShape::Arc { center, radius, .. } => {
            let (z, c) = split(frame.point(center));
            let major = v3::norm(c);
            if major <= eps {
                Surface::sphere(on(z), radius).with_axis(axis)
            } else if radius >= major - eps {
                return fail("an arc that reaches past the axis makes no surface this can hold");
            } else {
                Surface::torus(on(z), axis, major, radius)
            }
        }
    };
    Ok(Some(match out {
        Some(o) => surface.with_x_dir(o),
        None => surface,
    }))
}

/// Carries a profile through `steps`, making the solid it passes over. `whole`
/// for a single step that comes back to where it began.
fn carry(
    profile: &Profile,
    frame: &Frame,
    steps: &[Step],
    whole: bool,
    tolerance: f64,
) -> Result<Built, CadError> {
    let contours: Vec<&Vec<Segment>> = profile.contours().collect();
    let size = contours
        .iter()
        .flat_map(|c| c.iter())
        .map(|s| s.shape.length())
        .fold(0.0, f64::max);
    let eps = 1e-9 * size;

    // The frames between the steps.
    let mut frames = vec![*frame];
    for s in steps {
        let f = frames.last().unwrap();
        frames.push(match *s {
            Step::Straight(d) => Frame {
                origin: v3::add(f.origin, d),
                ..*f
            },
            Step::Turn { about, axis, angle } => f.turned(about, axis, angle),
        });
    }
    // Which way the solid lies from the first cap: with the frame's normal or
    // against it, and that decides which side of every outline is out.
    for (s, f) in steps.iter().zip(&frames) {
        let Step::Turn { about, axis, .. } = s else {
            continue;
        };
        let across = v3::cross(*axis, f.normal());
        let mut sides = (false, false);
        for p in contours.iter().flat_map(|c| sample(c)) {
            let d = v3::dot(v3::sub(f.point(p.1), *about), across);
            sides.0 |= d > eps;
            sides.1 |= d < -eps;
        }
        if v3::dot(*axis, f.normal()).abs() > 1e-9 {
            return fail("the axis is not in the profile's plane");
        }
        if sides.0 && sides.1 {
            return fail("the profile crosses the axis it turns about");
        }
    }
    let middle = {
        let s = sample(contours[0]);
        let n = s.len() as f64;
        s.iter()
            .fold([0.0; 2], |a, p| [a[0] + p.1[0] / n, a[1] + p.1[1] / n])
    };
    let ahead = match steps[0] {
        Step::Straight(d) => v3::dot(d, frame.normal()),
        Step::Turn { about, axis, angle } => {
            let r = v3::sub(frame.point(middle), about);
            v3::dot(v3::cross(axis, r), frame.normal()) * angle
        }
    };
    let forward = if ahead >= 0.0 { 1.0 } else { -1.0 };

    let mut m = Maker::new(tolerance)?;
    let caps = if whole {
        None
    } else {
        let mut cap = |f: &Frame, side: f64, source| {
            let n = v3::scale(f.normal(), side * forward);
            m.face(
                Surface::plane(f.origin, n).with_x_dir(f.x),
                f.origin,
                n,
                source,
            )
        };
        let last = frames.last().unwrap();
        Some((
            cap(frame, -1.0, FaceSource::Start),
            cap(last, 1.0, FaceSource::End),
        ))
    };

    for (ci, contour) in contours.iter().enumerate() {
        let n = contour.len();
        // `sides[k][i]`: segment i over step k, unless it stays on the axis.
        let mut sides: Vec<Vec<Option<usize>>> = Vec::new();
        for (k, step) in steps.iter().enumerate() {
            let f = &frames[k];
            let mut row = Vec::new();
            for s in contour.iter() {
                let mid = f.point(s.shape.at(0.5));
                let out = f.vector(outward(&s.shape, 0.5));
                let (surface, at, out) = match *step {
                    Step::Straight(d) => {
                        let surface = match s.shape {
                            SegmentShape::Line { from, to } => {
                                let along = v3::sub(f.point(to), f.point(from));
                                Surface::plane(mid, v3::cross(along, d)).with_x_dir(along)
                            }
                            SegmentShape::Arc { center, radius, .. } => {
                                let c = f.point(center);
                                Surface::cylinder(c, d, radius).with_x_dir(v3::sub(mid, c))
                            }
                        };
                        (Some(surface), mid, out)
                    }
                    Step::Turn { about, axis, angle } => {
                        let half = f.turned(about, axis, angle / 2.0);
                        let at = half.point(s.shape.at(0.5));
                        let out = half.vector(outward(&s.shape, 0.5));
                        (turned(&s.shape, &half, about, axis, at, size)?, at, out)
                    }
                };
                row.push(surface.map(|surface| {
                    let source = FaceSource::Side {
                        curve: s.curve,
                        piece: k * contours.len() + ci,
                    };
                    m.face(surface, at, out, source)
                }));
            }
            sides.push(row);
        }

        // Where each corner is on an axis it does not move about, so the
        // frames either side of that step share its vertex.
        let still = |k: usize, p: [f64; 2]| match steps[k] {
            Step::Straight(_) => false,
            Step::Turn { about, axis, .. } => {
                let d = v3::sub(frames[k].point(p), about);
                v3::norm(v3::cross(d, axis)) <= eps
            }
        };
        let runs: Vec<Vec<[f64; 2]>> = contour.iter().map(|s| run(&s.shape, tolerance)).collect();

        if whole {
            let Step::Turn { about, axis, .. } = steps[0] else {
                return fail("only a turn comes back to where it began");
            };
            // A rim for every corner off the axis.
            for i in 0..n {
                if n == 1 {
                    break;
                }
                let p = contour[i].shape.at(0.0);
                if still(0, p) {
                    continue;
                }
                let at = v3::sub(frame.point(p), about);
                let r = v3::norm(v3::cross(at, axis));
                let count = chords(r, TAU, tolerance);
                let mut rim: Vec<usize> = (0..count)
                    .map(|j| {
                        let a = TAU * j as f64 / count as f64;
                        m.vertex(v3::add(about, turn(at, axis, a)))
                    })
                    .collect();
                rim.push(rim[0]);
                let before = (i + n - 1) % n;
                if let (Some(a), Some(b)) = (sides[0][before], sides[0][i]) {
                    m.edge(a, b, rim);
                }
            }
            for (i, s) in contour.iter().enumerate() {
                let Some(fi) = sides[0][i] else { continue };
                let surface = m.surfaces[m.faces[fi].surface].clone();
                if matches!(surface, Surface::Plane { .. }) {
                    continue;
                }
                let v = span(&surface, |t| frame.point(s.shape.at(t)), 1);
                let f = &mut m.faces[fi];
                f.u_range = (-PI, PI);
                f.u_wraps = true;
                f.v_range = v;
                f.v_wraps = s.shape.is_circle();
            }
            continue;
        }

        // Every frame's own points of the outline.
        let mut rings: Vec<Vec<Vec<usize>>> = Vec::new();
        for (k, f) in frames.iter().enumerate() {
            let ring = runs
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    r.iter()
                        .enumerate()
                        .map(|(j, p)| {
                            if k > 0 && still(k - 1, *p) {
                                rings[k - 1][i][j]
                            } else {
                                m.vertex(f.point(*p))
                            }
                        })
                        .collect()
                })
                .collect();
            rings.push(ring);
        }
        let (start, end) = caps.unwrap();
        for (k, ring) in rings.iter().enumerate() {
            for i in 0..n {
                let mut v = ring[i].clone();
                v.push(ring[(i + 1) % n][0]);
                // A segment on the axis is one edge, between the faces that
                // turn about it.
                let behind = match k {
                    0 => Some(start),
                    _ => sides[k - 1][i],
                };
                let before = if k == rings.len() - 1 {
                    Some(end)
                } else {
                    sides[k][i]
                };
                match (behind, before) {
                    (Some(a), Some(b)) => m.edge(a, b, v),
                    (Some(a), None) => {
                        let b = if k + 1 == rings.len() - 1 {
                            Some(end)
                        } else {
                            sides[k + 1][i]
                        };
                        match b {
                            Some(b) => m.edge(a, b, v),
                            None => return fail("the profile rests on the axis of two bends"),
                        }
                    }
                    (None, _) => {}
                }
            }
        }
        for (k, step) in steps.iter().enumerate() {
            for i in 0..n {
                if n == 1 {
                    let fi = sides[k][0].unwrap();
                    let surface = m.surfaces[m.faces[fi].surface].clone();
                    let p = contour[0].shape.at(0.0);
                    let f = &frames[k];
                    let (u, v) = match *step {
                        Step::Straight(d) => {
                            let at = |t: f64| v3::add(f.point(p), v3::scale(d, t));
                            ((-PI, PI), span(&surface, at, 1))
                        }
                        Step::Turn { about, axis, angle } => {
                            let at = |t: f64| f.turned(about, axis, angle * t).point(p);
                            (span(&surface, at, 0), (-PI, PI))
                        }
                    };
                    let bend = matches!(step, Step::Turn { .. });
                    let face = &mut m.faces[fi];
                    (face.u_range, face.v_range) = (u, v);
                    (face.u_wraps, face.v_wraps) = (!bend, bend);
                    continue;
                }
                let p = contour[i].shape.at(0.0);
                if still(k, p) {
                    continue;
                }
                let mut v = vec![rings[k][i][0]];
                if let Step::Turn { about, axis, angle } = *step {
                    let r = v3::sub(frames[k].point(p), about);
                    let count = chords(v3::norm(v3::cross(r, axis)), angle, tolerance);
                    for j in 1..count {
                        let a = angle * j as f64 / count as f64;
                        v.push(m.vertex(v3::add(about, turn(r, axis, a))));
                    }
                }
                v.push(rings[k + 1][i][0]);
                let before = (i + n - 1) % n;
                if let (Some(a), Some(b)) = (sides[k][before], sides[k][i]) {
                    m.edge(a, b, v);
                }
            }
        }
    }
    m.finish()
}

/// How far a curve on a surface runs in one of its parameters, followed so
/// that it does not jump at a whole turn.
fn span(surface: &Surface, at: impl Fn(f64) -> V3, which: usize) -> (f64, f64) {
    const N: usize = 16;
    let period = match which {
        0 => surface.period().0,
        _ => surface.period().1,
    };
    let mut values: Vec<f64> = Vec::with_capacity(N + 1);
    // From the middle outwards, where the parameter is surest.
    let read = |t: f64, near: Option<f64>| {
        let (u, v) = surface.invert(at(t)).unwrap_or((0.0, 0.0));
        let x = if which == 0 { u } else { v };
        match (period, near) {
            (Some(p), Some(n)) => x - p * ((x - n) / p).round(),
            _ => x,
        }
    };
    let middle = read(0.5, None);
    values.push(middle);
    for way in [-1.0, 1.0] {
        let mut last = middle;
        for i in 1..=N / 2 {
            last = read(0.5 + way * i as f64 / N as f64, Some(last));
            values.push(last);
        }
    }
    values
        .iter()
        .fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)))
}

/// A segment as a NURBS curve in space.
pub(super) fn curve(s: &SegmentShape, f: &Frame) -> Result<NurbsCurve, CadError> {
    let bad = |e| CadError(format!("a section is not a curve: {e:?}"));
    match *s {
        SegmentShape::Line { from, to } => Ok(construct::line(f.point(from), f.point(to))),
        SegmentShape::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            // Rational quadratics of no more than a quarter turn each.
            let n = (sweep.abs() / FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
            let step = sweep / n as f64;
            let w = (step / 2.0).cos();
            let at = |a: f64, r: f64| -> V3 {
                f.point([center[0] + r * a.cos(), center[1] + r * a.sin()])
            };
            let mut control: Vec<V4> = Vec::new();
            let mut knots = vec![0.0; 3];
            let mut push = |p: V3, w: f64| control.push([p[0] * w, p[1] * w, p[2] * w, w]);
            push(at(start, radius), 1.0);
            for i in 0..n {
                let a = start + step * i as f64;
                push(at(a + step / 2.0, radius / w), w);
                push(at(a + step, radius), 1.0);
                if i + 1 < n {
                    knots.extend([(i + 1) as f64 / n as f64; 2]);
                }
            }
            knots.extend([1.0; 3]);
            NurbsCurve::from_homogeneous(2, knots, control).map_err(bad)
        }
    }
}

/// Joins two or more profiles, each on its own plane, into a solid: straight
/// from each to the next where `smooth` is false, and in one flowing surface
/// through them all where it is true.
///
/// Profiles must match: as many holes and, in each outline, as many sides. A
/// circle matches any outline, being cut into as many arcs.
pub fn loft(
    sections: &[(Profile, Frame)],
    smooth: bool,
    tolerance: f64,
) -> Result<Built, CadError> {
    if sections.len() < 2 {
        return fail("a loft needs two or more sections");
    }
    let holes = sections[0].0.holes.len();
    if sections.iter().any(|s| s.0.holes.len() != holes) {
        return fail("the sections have different numbers of holes");
    }
    let last = sections.len() - 1;
    // Out of the first section towards the second, whichever way it faces.
    let place = |k: usize| {
        let (p, f) = &sections[k];
        let s = sample(&p.outer);
        let sum = s.iter().fold([0.0; 3], |a, q| v3::add(a, f.point(q.1)));
        v3::scale(sum, 1.0 / s.len() as f64)
    };
    let centers: Vec<V3> = (0..=last).map(place).collect();
    let side = |k: usize| {
        let towards = v3::sub(centers[(k + 1).min(last)], centers[k.saturating_sub(1)]);
        v3::dot(towards, sections[k].1.normal())
    };
    if (0..=last).any(|k| side(k).abs() < 1e-12) {
        return fail("a section lies along the way to the next");
    }
    let forward = side(0).signum();
    if (0..=last).any(|k| side(k).signum() != forward) {
        return fail("the sections face different ways");
    }

    let mut m = Maker::new(tolerance)?;
    let mut cap = |k: usize, way: f64, source| {
        let f = &sections[k].1;
        let n = v3::scale(f.normal(), way * forward);
        m.face(
            Surface::plane(f.origin, n).with_x_dir(f.x),
            f.origin,
            n,
            source,
        )
    };
    let caps = (
        cap(0, -1.0, FaceSource::Start),
        cap(last, 1.0, FaceSource::End),
    );

    for c in 0..=holes {
        let raw: Vec<&Vec<Segment>> = sections
            .iter()
            .map(|(p, _)| p.contours().nth(c).unwrap())
            .collect();
        let n = raw
            .iter()
            .find(|r| !r[0].shape.is_circle())
            .map_or(2, |r| r.len());
        if raw.iter().any(|r| !r[0].shape.is_circle() && r.len() != n) {
            return fail("the sections have different numbers of sides");
        }
        // Lined up, each with the one before it.
        let mut rows: Vec<Vec<Segment>> = Vec::new();
        let model = raw.iter().position(|r| !r[0].shape.is_circle());
        for (k, r) in raw.iter().enumerate() {
            let f = &sections[k].1;
            let against: Option<Vec<V3>> = match (rows.last(), model) {
                (Some(prev), _) => {
                    let g = &sections[k - 1].1;
                    Some(prev.iter().map(|s| g.point(s.shape.at(0.0))).collect())
                }
                (None, Some(j)) => {
                    let g = &sections[j].1;
                    Some(raw[j].iter().map(|s| g.point(s.shape.at(0.0))).collect())
                }
                (None, None) => None,
            };
            rows.push(line_up(r, f, n, against.as_deref())?);
        }
        // The stations' parameters, shared by every side so that they meet.
        let mut params = vec![0.0];
        for k in 1..=last {
            let step: f64 = (0..n)
                .map(|i| {
                    v3::dist(
                        sections[k - 1].1.point(rows[k - 1][i].shape.at(0.0)),
                        sections[k].1.point(rows[k][i].shape.at(0.0)),
                    )
                })
                .sum::<f64>()
                / n as f64;
            params.push(params[k - 1] + step);
        }
        let total = params[last];
        if total.is_nan() || params.windows(2).any(|w| w[1] - w[0] <= 1e-9 * total) {
            return fail("two sections are in the same place");
        }
        params.iter_mut().for_each(|p| *p /= total);
        params[last] = 1.0;

        // `spans`: the sections each surface goes through.
        let spans: Vec<(usize, usize)> = if smooth {
            vec![(0, last)]
        } else {
            (0..last).map(|k| (k, k + 1)).collect()
        };
        let mut sides: Vec<Vec<usize>> = Vec::new();
        let mut surfaces: Vec<Vec<crate::nurbs::NurbsSurface>> = Vec::new();
        for (sp, &(a, b)) in spans.iter().enumerate() {
            let (p0, p1) = (params[a], params[b]);
            let at: Vec<f64> = params[a..=b].iter().map(|p| (p - p0) / (p1 - p0)).collect();
            let mut row = Vec::new();
            let mut nurbs = Vec::new();
            for i in 0..n {
                let curves = (a..=b)
                    .map(|k| curve(&rows[k][i].shape, &sections[k].1))
                    .collect::<Result<Vec<_>, _>>()?;
                let s = construct::loft_at(&curves, &at, 3)
                    .map_err(|e| CadError(format!("the sections do not loft: {e:?}")))?;
                let mid = s.point(0.5, 0.5);
                // Out: to the right of the outline, the solid being ahead.
                let d = s.derivatives(0.5, 0.5, 1);
                let out = v3::scale(v3::cross(d[1][0], d[0][1]), forward);
                let source = FaceSource::Side {
                    curve: rows[a][i].curve,
                    piece: sp * (holes + 1) + c,
                };
                let surface = flat(&s, tolerance).unwrap_or_else(|| Surface::nurbs(s.clone()));
                row.push(m.face(surface, mid, out, source));
                nurbs.push(s);
            }
            sides.push(row);
            surfaces.push(nurbs);
        }
        // Rings where surfaces end, then the lines up their sides.
        let mut stations: Vec<usize> = spans.iter().map(|s| s.0).collect();
        stations.push(last);
        let mut rings: Vec<Vec<Vec<usize>>> = Vec::new();
        for &k in &stations {
            let f = &sections[k].1;
            let ring: Vec<Vec<usize>> = rows[k]
                .iter()
                .map(|s| {
                    run(&s.shape, tolerance)
                        .into_iter()
                        .map(|p| m.vertex(f.point(p)))
                        .collect()
                })
                .collect();
            rings.push(ring);
        }
        for (r, ring) in rings.iter().enumerate() {
            for i in 0..n {
                let mut v = ring[i].clone();
                v.push(ring[(i + 1) % n][0]);
                let behind = if r == 0 { caps.0 } else { sides[r - 1][i] };
                let before = if r == spans.len() {
                    caps.1
                } else {
                    sides[r][i]
                };
                m.edge(behind, before, v);
            }
        }
        for (sp, nurbs) in surfaces.iter().enumerate() {
            for (i, s) in nurbs.iter().enumerate() {
                let mut v = vec![rings[sp][i][0]];
                if smooth && last > 1 {
                    for p in curve_points(&|t| Ok(s.point(0.0, t)), tolerance)? {
                        v.push(m.vertex(p));
                    }
                }
                v.push(rings[sp + 1][i][0]);
                m.edge(sides[sp][(i + n - 1) % n], sides[sp][i], v);
            }
        }
    }
    let built = m.finish()?;
    check_apart(&built.body, tolerance, "the sections make sides that cross")?;
    Ok(built)
}

/// A lofted surface that is really a plane, as one.
fn flat(s: &crate::nurbs::NurbsSurface, tolerance: f64) -> Option<Surface> {
    let n = s.normal(0.5, 0.5)?;
    let o = s.point(0.5, 0.5);
    let within = 1e-6 * tolerance;
    let all = (0..s.n_u()).all(|i| {
        (0..s.n_v()).all(|j| v3::dot(v3::sub(s.control_point(i, j), o), n).abs() <= within)
    });
    all.then(|| Surface::plane(o, n))
}

/// An outline starting at the side that puts its corners nearest `against`;
/// a circle cut into `n` arcs at the angles of those points.
fn line_up(
    contour: &[Segment],
    frame: &Frame,
    n: usize,
    against: Option<&[V3]>,
) -> Result<Vec<Segment>, CadError> {
    let s = contour[0];
    if let (
        true,
        SegmentShape::Arc {
            center,
            radius,
            start,
            sweep,
        },
    ) = (s.shape.is_circle(), s.shape)
    {
        let way = sweep.signum();
        let angles: Vec<f64> = match against {
            None => (0..n)
                .map(|i| start + way * TAU * i as f64 / n as f64)
                .collect(),
            Some(p) => {
                let mut out: Vec<f64> = Vec::new();
                for q in p {
                    let q = frame.place(*q);
                    let a = (q[1] - center[1]).atan2(q[0] - center[0]);
                    let a = match out.last() {
                        None => a,
                        Some(&l) => l + way * ((a - l) * way).rem_euclid(TAU),
                    };
                    out.push(a);
                }
                out
            }
        };
        return (0..n)
            .map(|i| {
                let end = if i + 1 < n {
                    angles[i + 1]
                } else {
                    angles[0] + way * TAU
                };
                let sweep = end - angles[i];
                if sweep * way <= 1e-6 {
                    return fail("a circle cannot be matched to the next section's corners");
                }
                Ok(Segment {
                    curve: s.curve,
                    shape: SegmentShape::Arc {
                        center,
                        radius,
                        start: angles[i],
                        sweep,
                    },
                })
            })
            .collect();
    }
    let Some(p) = against else {
        return Ok(contour.to_vec());
    };
    let cost = |by: usize| -> f64 {
        (0..n)
            .map(|i| v3::dist(frame.point(contour[(i + by) % n].shape.at(0.0)), p[i]).powi(2))
            .sum()
    };
    let by = (0..n)
        .min_by(|&a, &b| cost(a).total_cmp(&cost(b)))
        .unwrap_or(0);
    Ok((0..n).map(|i| contour[(i + by) % n]).collect())
}
