//! Edges rounded by a ball that rolls along them, whatever the faces beside
//! them are.
//!
//! [`Body::fillet`] gives exact cylinders, tori and balls where faces are flat
//! or round. Here the ball's way is worked out place by place, and the face it
//! leaves is a spline surface within a tolerance of it: round across, and
//! tangent to both faces along the edge.

use std::collections::HashMap;

use super::body::{Body, Edge, Face, TrimLoop};
use super::sew::{outline, turn_round};
use super::Surface;
use crate::nurbs::construct::loft_at;
use crate::nurbs::{v3, NurbsCurve, NurbsSurface, V3};

/// Why an edge could not be rounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollError(pub String);

impl std::fmt::Display for RollError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RollError {}

fn fail<T>(m: impl Into<String>) -> Result<T, RollError> {
    Err(RollError(m.into()))
}

type Uv = (f64, f64);

/// The ball at one place along an edge.
#[derive(Debug, Clone, Copy)]
struct Ball {
    middle: V3,
    /// Where it touches the two faces, and there on their surfaces.
    touch: [V3; 2],
    uv: [Uv; 2],
}

impl Ball {
    /// The arc between the touches: its middle control point and that one's
    /// weight.
    fn arc(&self, radius: f64) -> (V3, f64) {
        let [a, b] = self.touch.map(|t| v3::sub(t, self.middle));
        let r2 = radius * radius;
        let dot = v3::dot(a, b);
        let m = v3::scale(v3::add(a, b), r2 / (r2 + dot));
        (
            v3::add(self.middle, m),
            ((1.0 + dot / r2) * 0.5).max(0.0).sqrt(),
        )
    }

    /// On the arc, from the first touch to the second.
    fn on(&self, radius: f64, u: f64) -> V3 {
        let (m, w) = self.arc(radius);
        let b = [(1.0 - u) * (1.0 - u), 2.0 * u * (1.0 - u) * w, u * u];
        let p = [self.touch[0], m, self.touch[1]];
        let sum = (0..3).fold([0.0; 3], |s, k| v3::add(s, v3::scale(p[k], b[k])));
        v3::scale(sum, 1.0 / (b[0] + b[1] + b[2]))
    }
}

struct Roll<'a> {
    /// Their surfaces, going on past where they end.
    faces: [&'a Surface; 2],
    /// The side of each that the ball is on, by its normal.
    side: [f64; 2],
    radius: f64,
    tolerance: f64,
    edge: NurbsCurve,
    long: f64,
    closed: bool,
}

impl Roll<'_> {
    /// A place along the edge, going on straight past its ends, and the way
    /// on there.
    fn along(&self, s: f64) -> Option<(V3, V3)> {
        let (a, b) = self.edge.domain();
        let s = if self.closed {
            s.rem_euclid(self.long)
        } else {
            s
        };
        let t = s.clamp(0.0, self.long) / self.long;
        let t = a + (b - a) * t;
        let way = self.edge.tangent(t)?;
        let over = s - s.clamp(0.0, self.long);
        let p = self.edge.point(t);
        Some((v3::add(p, v3::scale(way, over)), way))
    }

    /// The ball whose middle is level with a place along the edge.
    fn ball(&self, s: f64, near: &Ball) -> Option<Ball> {
        let (p, way) = self.along(s)?;
        let mut c = near.middle;
        // On to the level first, so that what is near stays near.
        c = v3::add(c, v3::scale(way, v3::dot(v3::sub(p, c), way)));
        let mut uv = near.uv;
        for _ in 0..60 {
            let mut rows = [([0.0; 3], 0.0); 3];
            let mut touch = [[0.0; 3]; 2];
            for k in 0..2 {
                // Over a seam it is found from scratch.
                let (at, d, n) = [Some(uv[k]), None].into_iter().find_map(|near| {
                    let (at, d, n) = self.faces[k].foot(c, near)?;
                    let n = n?;
                    // A foot beside the end of a surface is none.
                    let off = v3::sub(c, self.faces[k].point(at.0, at.1));
                    let level = v3::sub(off, v3::scale(n, v3::dot(off, n)));
                    let fine = v3::norm(level) <= 1e-6 * self.radius + 1e-2 * self.tolerance;
                    fine.then_some((at, d, n))
                })?;
                touch[k] = self.faces[k].point(at.0, at.1);
                uv[k] = at;
                rows[k] = (n, self.side[k] * self.radius - d);
            }
            rows[2] = (way, v3::dot(v3::sub(p, c), way));
            let step = solve(rows)?;
            let l = v3::norm(step);
            let held = if l > self.radius {
                v3::scale(step, self.radius / l)
            } else {
                step
            };
            c = v3::add(c, held);
            if l < 1e-4 * self.tolerance {
                return Some(Ball {
                    middle: c,
                    touch,
                    uv,
                });
            }
        }
        None
    }

    /// The same, going there in steps.
    fn walk(&self, from: (f64, Ball), to: f64) -> Option<Ball> {
        let (mut s, mut b) = from;
        let mut step = 0.25 * self.radius;
        while s != to {
            let next = if (to - s).abs() <= step {
                to
            } else {
                s + step * (to - s).signum()
            };
            match self.ball(next, &b) {
                Some(n) if v3::dist(n.middle, b.middle) < 6.0 * step => (s, b) = (next, n),
                _ => {
                    step *= 0.5;
                    if step < 1e-9 * self.radius {
                        return None;
                    }
                }
            }
        }
        Some(b)
    }
}

/// The vector whose products with three others are given.
fn solve(r: [(V3, f64); 3]) -> Option<V3> {
    let c = [
        v3::cross(r[1].0, r[2].0),
        v3::cross(r[2].0, r[0].0),
        v3::cross(r[0].0, r[1].0),
    ];
    let det = v3::dot(r[0].0, c[0]);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = (0..3).fold([0.0; 3], |s, k| v3::add(s, v3::scale(c[k], r[k].1)));
    Some(v3::scale(s, 1.0 / det))
}

/// One end of the edge: the vertex, and what is there.
struct End {
    vertex: usize,
    /// The edges that go on from it on the two faces.
    next: [usize; 2],
    /// The face between those two, where it is no open side.
    face: Option<usize>,
    /// How far along the edge the round ends, for shares of the way across.
    at: Vec<(f64, f64)>,
    /// The vertices of its end, from the first face to the second.
    run: Vec<usize>,
}

fn distance_to(p: V3, a: V3, b: V3) -> f64 {
    let ab = v3::sub(b, a);
    let l = v3::dot(ab, ab);
    let t = if l > 0.0 {
        (v3::dot(v3::sub(p, a), ab) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    v3::dist(p, v3::add(a, v3::scale(ab, t)))
}

impl Body {
    /// Edges rounded by a ball of `radius` rolling along them, between faces of
    /// any kind, one after the other.
    ///
    /// Each edge is a whole ring, or ends where one other face meets its two,
    /// or at the open sides of a sheet. What is left is within `tolerance` of
    /// where the ball goes. The edges keep their numbers: where one was, there
    /// is the one along its first face now. Faces keep theirs too, and the
    /// rounds come after them in turn.
    ///
    /// For flat and round faces [`Body::fillet`] is exact, and rounds corners.
    ///
    /// ```
    /// use threers::brep::{enclose, Body};
    /// use threers::nurbs::construct::{interpolate, line, plane};
    /// use threers::nurbs::{loft, V3};
    ///
    /// // A block with a wavy top.
    /// let wave = |y: f64| {
    ///     let p: Vec<V3> = (0..9).map(|i| [i as f64 - 4.0, y, 0.3 * (i as f64).sin()]).collect();
    ///     interpolate(&p, false).unwrap().0
    /// };
    /// let top = loft(&[wave(-4.0), wave(4.0)], 1).unwrap();
    /// let side = |o: V3, u: V3, v: V3| plane(o, u, v);
    /// let all = [
    ///     top,
    ///     side([-4.0, -4.0, -2.0], [8.0, 0.0, 0.0], [0.0, 8.0, 0.0]),
    ///     side([-3.0, -4.0, -3.0], [0.0, 8.0, 0.0], [0.0, 0.0, 4.0]),
    ///     side([3.0, -4.0, -3.0], [0.0, 8.0, 0.0], [0.0, 0.0, 4.0]),
    ///     side([-4.0, -3.0, -3.0], [8.0, 0.0, 0.0], [0.0, 0.0, 4.0]),
    ///     side([-4.0, 3.0, -3.0], [8.0, 0.0, 0.0], [0.0, 0.0, 4.0]),
    /// ];
    /// let sheets: Vec<Body> = all.iter().map(|s| Body::sheet(s, 1e-3)).collect();
    /// let block = enclose(&sheets, 1e-3)?.solid()?;
    /// // The edge along the front of the top.
    /// let front = (0..block.edges().len())
    ///     .find(|&e| {
    ///         let mut at = block.edges()[e].vertices.iter().map(|&v| block.vertices()[v]);
    ///         at.all(|p| (p[1] + 3.0).abs() < 1e-3 && p[2] > -1.0)
    ///     })
    ///     .unwrap();
    /// let round = block.roll(&[front], 0.3, 1e-3)?;
    /// assert_eq!(round.faces().len(), 7);
    /// assert!(round.is_valid_solid(2e-3));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn roll(&self, edges: &[usize], radius: f64, tolerance: f64) -> Result<Body, RollError> {
        if !(radius > 0.0 && radius.is_finite() && tolerance > 0.0 && tolerance.is_finite()) {
            return fail("a radius and a tolerance are above 0");
        }
        let mut body = self.clone();
        for &e in edges {
            body = rolled(&body, e, radius, tolerance)
                .map_err(|m| RollError(format!("edge {e} cannot be rounded: {}", m.0)))?;
        }
        Ok(body)
    }
}

/// A spline surface going on as it was by about `reach` past each side where it
/// ends; others go on by themselves.
fn longer(s: &Surface, reach: f64) -> Surface {
    let Surface::Nurbs(n) = s else {
        return s.clone();
    };
    let round = super::body::closes(s);
    let mut out = (**n).clone();
    for along_u in [true, false] {
        if round[usize::from(!along_u)].is_some() {
            continue;
        }
        for high in [false, true] {
            // How fast it goes there, where it goes slowest.
            let (d, e) = if along_u {
                (out.domain_u(), out.domain_v())
            } else {
                (out.domain_v(), out.domain_u())
            };
            let end = if high { d.1 } else { d.0 };
            let speed = (0..=8)
                .map(|i| {
                    let t = e.0 + (e.1 - e.0) * i as f64 / 8.0;
                    let (u, v) = if along_u { (end, t) } else { (t, end) };
                    let d = out.derivatives_fixed(u, v, 1);
                    v3::norm(if along_u { d[1][0] } else { d[0][1] })
                })
                .fold(f64::MAX, f64::min);
            if speed <= 1e-6 * reach / (d.1 - d.0) {
                continue;
            }
            let by = (reach / speed).min(0.5 * (d.1 - d.0));
            for part in [1.0, 0.5, 0.25] {
                if let Some(l) = crate::nurbs::knot::extend(&out, along_u, high, by * part) {
                    out = l;
                    break;
                }
            }
        }
    }
    Surface::nurbs(out)
}

/// A cubic through places, by shares of its length.
fn curve_through(p: &[V3], closed: bool) -> Option<NurbsCurve> {
    let n = p.len();
    if n < 2 {
        return None;
    }
    let mut at = vec![0.0];
    for w in p.windows(2) {
        let l = v3::dist(w[0], w[1]);
        if l <= 0.0 {
            return None;
        }
        at.push(at[at.len() - 1] + l);
    }
    let rise = |i: usize| v3::scale(v3::sub(p[i + 1], p[i]), 1.0 / (at[i + 1] - at[i]));
    let between = |a: V3, la: f64, b: V3, lb: f64| {
        let s = v3::add(v3::scale(a, lb), v3::scale(b, la));
        v3::scale(s, 1.0 / (la + lb))
    };
    let inner = |i: usize| between(rise(i - 1), at[i] - at[i - 1], rise(i), at[i + 1] - at[i]);
    let ring = || between(rise(n - 2), at[n - 1] - at[n - 2], rise(0), at[1]);
    let slope = |i: usize| match i {
        _ if n == 2 => rise(0),
        0 if closed => ring(),
        0 => v3::sub(v3::scale(rise(0), 2.0), inner(1)),
        i if i == n - 1 && closed => ring(),
        i if i == n - 1 => v3::sub(v3::scale(rise(n - 2), 2.0), inner(n - 2)),
        i => inner(i),
    };
    let mut control = vec![p[0]];
    let mut knots = vec![0.0; 4];
    for i in 0..n - 1 {
        let h = (at[i + 1] - at[i]) / 3.0;
        control.push(v3::add(p[i], v3::scale(slope(i), h)));
        control.push(v3::sub(p[i + 1], v3::scale(slope(i + 1), h)));
        control.push(p[i + 1]);
        knots.extend([at[i + 1]; 3]);
    }
    knots.push(at[n - 1]);
    NurbsCurve::new(3, knots, &control, None).ok()
}

fn rolled(body: &Body, e: usize, radius: f64, tolerance: f64) -> Result<Body, RollError> {
    let Some(edge) = body.edges().get(e) else {
        return fail("there is no such edge");
    };
    let own: Vec<usize> = (0..body.faces().len())
        .filter(|&f| body.faces()[f].edges.contains(&e))
        .collect();
    let [fa, fb] = own[..] else {
        return fail("it is not between two faces");
    };
    let loops: Vec<Vec<TrimLoop>> = (0..body.faces().len())
        .map(|f| body.face_loops(f))
        .collect();
    let surface = |f: usize| &body.surfaces()[body.faces()[f].surface];
    let run: Vec<V3> = edge.vertices.iter().map(|&v| body.vertices()[v]).collect();
    let Some(curve) = curve_through(&run, edge.closed) else {
        return fail("it has no length");
    };
    let long = curve.domain().1;

    // Into each face from the middle of the edge.
    let k = run.len() / 2;
    let (v0, v1) = (edge.vertices[k - 1], edge.vertices[k]);
    let inward = |f: usize| -> Option<(V3, V3, bool)> {
        for l in &loops[f] {
            let n = l.vertices.len();
            for i in 0..n {
                let j = (i + 1) % n;
                let there = (l.vertices[i], l.vertices[j]);
                if there != (v0, v1) && there != (v1, v0) {
                    continue;
                }
                let (p, q) = (l.uv[i], l.uv[j]);
                let m = (0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1]));
                let n = surface(f).normal(m.0, m.1)?;
                let way =
                    v3::normalize(v3::sub(body.vertices()[there.1], body.vertices()[there.0]))?;
                // A loop has its face on the left, seen from where the normal
                // is.
                return Some((v3::normalize(v3::cross(n, way))?, n, there == (v0, v1)));
            }
        }
        None
    };
    let (Some(ia), Some(ib)) = (inward(fa), inward(fb)) else {
        return fail("it is not on its faces' outlines");
    };
    let Some(half) = v3::normalize(v3::add(ia.0, ib.0)).filter(|_| {
        let c = v3::dot(ia.0, ib.0);
        c > -0.9999 && c < 0.9999
    }) else {
        return fail("its faces run on into each other");
    };
    let further = [fa, fb].map(|f| longer(surface(f), 3.0 * radius));
    let roll = Roll {
        faces: [&further[0], &further[1]],
        side: [ia.1, ib.1].map(|n| v3::dot(n, half).signum()),
        radius,
        tolerance,
        edge: curve,
        long,
        closed: edge.closed,
    };
    // From the middle of the edge, a little ball first and then the whole.
    let middle = {
        let s = {
            let far = |i: usize| v3::dist(run[i], run[i - 1]);
            (1..k).map(far).sum::<f64>() + 0.5 * far(k)
        };
        let (p, _) = roll
            .along(s)
            .ok_or_else(|| RollError("it has a kink".into()))?;
        let lean = v3::dot(half, ia.0).clamp(-1.0, 1.0);
        let deep = (1.0 - lean * lean).sqrt().max(1e-3);
        let at = |f: usize| surface(f).invert(p);
        let (Some(ua), Some(ub)) = (at(fa), at(fb)) else {
            return fail("it is not on its faces");
        };
        let mut now: Option<Ball> = None;
        for part in (1..=8).map(|i| i as f64 / 8.0) {
            let small = Roll {
                radius: radius * part,
                edge: roll.edge.clone(),
                ..roll
            };
            let from = now.unwrap_or(Ball {
                middle: v3::add(p, v3::scale(half, small.radius / deep)),
                touch: [p; 2],
                uv: [ua, ub],
            });
            now = small.ball(s, &from);
            if now.is_none() {
                return fail("the ball does not fit between its faces");
            }
        }
        (s, now.unwrap())
    };

    // Where it starts and ends.
    let mut vertices = body.vertices().to_vec();
    let mut ends: Vec<End> = Vec::new();
    let across = {
        // Chords of the arc within the tolerance, however far round it goes.
        let b = middle.1;
        let [a, c] = b.touch.map(|t| v3::sub(t, b.middle));
        let turn = (v3::dot(a, c) / (radius * radius)).clamp(-1.0, 1.0).acos();
        let step = (8.0 * tolerance / radius).sqrt().min(0.5);
        ((turn / step).ceil() as usize).clamp(4, 256)
    };
    if !edge.closed {
        for (which, &v) in [&edge.vertices[0], &edge.vertices[run.len() - 1]]
            .into_iter()
            .enumerate()
        {
            let other = |f: usize| {
                let on = |x: &usize| {
                    let r = &body.edges()[*x].vertices;
                    *x != e && (r[0] == v || r[r.len() - 1] == v)
                };
                let mut all = body.faces()[f].edges.iter().copied().filter(on);
                all.next().filter(|_| all.next().is_none())
            };
            let (Some(na), Some(nb)) = (other(fa), other(fb)) else {
                return fail("more than its two faces and one other meet at an end of it");
            };
            let holds = |f: &usize, x: usize| body.faces()[*f].edges.contains(&x);
            let third: Vec<usize> = (0..body.faces().len())
                .filter(|f| *f != fa && *f != fb && (holds(f, na) || holds(f, nb)))
                .collect();
            let face = match third[..] {
                [] => None,
                [f] if holds(&f, na) && holds(&f, nb) => Some(f),
                _ => return fail("more than its two faces and one other meet at an end of it"),
            };
            let start = if which == 0 { 0.0 } else { long };
            let out = if which == 0 { -1.0 } else { 1.0 };
            let at = match face {
                Some(f) => {
                    let s = &longer(surface(f), 3.0 * radius);
                    let shares = (0..=across).map(|i| i as f64 / across as f64);
                    let each = shares.map(|u| {
                        ends_on(&roll, middle, start, out, &|b: &Ball| {
                            s.signed_distance(b.on(radius, u))
                        })
                        .map(|t| (u, t))
                    });
                    each.collect::<Option<Vec<_>>>()
                }
                None => {
                    let side = |k: usize, f: usize| {
                        let inside = |b: &Ball| {
                            let (u, v) = b.uv[k];
                            let on = loops[f].iter().find(|l| l.is_outer());
                            let period = surface(f).period();
                            let hole = |l: &TrimLoop| l.is_hole() && l.contains([u, v], period);
                            on.is_none_or(|l| l.contains([u, v], period))
                                && !loops[f].iter().any(hole)
                        };
                        ends_at(&roll, middle, start, out, &inside)
                    };
                    match (side(0, fa), side(1, fb)) {
                        (Some(a), Some(b)) => Some(
                            (0..=across)
                                .map(|i| i as f64 / across as f64)
                                .map(|u| (u, a + (b - a) * u))
                                .collect(),
                        ),
                        _ => None,
                    }
                }
            };
            let Some(at) = at else {
                return fail("the round does not come to the face at its end");
            };
            ends.push(End {
                vertex: v,
                next: [na, nb],
                face,
                at,
                run: Vec::new(),
            });
        }
    }
    // Where a face closes on itself its seam comes to the ring.
    let mut seams: Vec<(usize, usize)> = Vec::new();
    if edge.closed {
        for (k, f) in [fa, fb].into_iter().enumerate() {
            for &x in &body.faces()[f].edges {
                let r = &body.edges()[x].vertices;
                let on = [r[0], r[r.len() - 1]].map(|v| edge.vertices.contains(&v));
                if x != e && on.contains(&true) && !seams.contains(&(x, k)) {
                    let begins = [r[0], r[r.len() - 1]].contains(&edge.vertices[0]);
                    if on == [true, true] || !begins || !seams.is_empty() {
                        return fail("more than one other edge comes to it");
                    }
                    seams.push((x, k));
                }
            }
        }
    }
    let (lo, hi) = match &ends[..] {
        [a, b] => (
            a.at.iter().map(|p| p.1).fold(f64::MAX, f64::min),
            b.at.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        ),
        _ => {
            let from = seams.first().map_or(Some(0.0), |(x, k)| {
                let f = [fa, fb][*k];
                seam_at(
                    &roll,
                    middle,
                    *k,
                    surface(f),
                    &loops[f],
                    &body.edges()[*x].vertices,
                )
            });
            let Some(from) = from else {
                return fail("the ball does not come over the seam of a face");
            };
            (from, from + long)
        }
    };
    let meet = |u: usize| ends.len() == 2 && ends[0].at[u].1 >= ends[1].at[u].1;
    if (0..=across).any(meet) {
        return fail("its ends are nearer than the ball is big");
    }

    // The face the ball leaves, and the places it touches along.
    let (strip, balls) = strip(&roll, middle, lo, hi, edge.closed)?;
    let span = hi - lo;
    let share = |s: f64| (s - lo) / span;
    let seat = |k: usize, s: f64, near: &Ball, from: f64| -> Result<Ball, RollError> {
        let _ = k;
        roll.walk((from, *near), s)
            .ok_or_else(|| RollError("the ball gets stuck".into()))
    };
    let mut strip_uv: HashMap<usize, [f64; 2]> = HashMap::new();
    let mut add = |p: V3, uv: [f64; 2], all: &mut Vec<V3>| {
        all.push(p);
        strip_uv.insert(all.len() - 1, uv);
        all.len() - 1
    };
    let nearest = |s: f64| {
        let by = |b: &&(f64, Ball)| (b.0 - s).abs();
        *balls.iter().min_by(|a, b| by(a).total_cmp(&by(b))).unwrap()
    };
    for end in &mut ends {
        for &(u, s) in &end.at {
            let (from, near) = nearest(s);
            let b = seat(0, s, &near, from)?;
            let p = match end.face {
                // On the face itself, whatever rounding says.
                Some(f) if u > 0.0 && u < 1.0 => {
                    let q = b.on(radius, u);
                    let s = surface(f);
                    s.invert(q).map_or(q, |(x, y)| s.point(x, y))
                }
                _ => b.on(radius, u),
            };
            end.run.push(add(p, [u, share(s)], &mut vertices));
        }
    }
    // Along the two faces, fine enough to follow.
    let mut rails: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for k in 0..2 {
        let (from, to) = match &ends[..] {
            [a, b] => {
                let i = k * across;
                (a.at[i].1, b.at[i].1)
            }
            _ => (lo, hi),
        };
        let mut stops = vec![from, to];
        if edge.closed {
            let part = |i: usize| from + (to - from) * i as f64 / 8.0;
            stops = (0..=8).map(part).collect();
        }
        let mut places: Vec<(f64, Ball)> = Vec::new();
        for s in stops {
            let (f, near) = nearest(s);
            places.push((s, seat(k, s, &near, f)?));
        }
        let mut i = 0;
        while i + 1 < places.len() {
            let (a, b) = (places[i], places[i + 1]);
            let m = 0.5 * (a.0 + b.0);
            let c = seat(k, m, &a.1, a.0)?;
            let off = distance_to(c.touch[k], a.1.touch[k], b.1.touch[k]);
            let quarter = 0.5 * (a.0 + m);
            let d = seat(k, quarter, &a.1, a.0)?;
            let off = off.max(distance_to(d.touch[k], a.1.touch[k], b.1.touch[k]));
            if off > 0.5 * tolerance {
                if places.len() > 20_000 {
                    return fail("the round cannot be followed");
                }
                places.insert(i + 1, (m, c));
            } else {
                i += 1;
            }
        }
        let n = places.len();
        for (i, (s, b)) in places.iter().enumerate() {
            let at = [k as f64, share(*s)];
            let id = match (&ends[..], i) {
                ([a, _], 0) => a.run[k * across],
                ([_, b], i) if i == n - 1 => b.run[k * across],
                ([], i) if i == n - 1 => rails[k][0],
                _ => add(b.touch[k], at, &mut vertices),
            };
            rails[k].push(id);
        }
    }

    // The faces, with the edge's run taken out of their outlines and the new
    // ones put in.
    let mut surfaces = body.surfaces().to_vec();
    let mut edges = body.edges().to_vec();
    let mut faces: Vec<Face> = body.faces().to_vec();
    surfaces.push(Surface::nurbs(strip));
    let skin = surfaces.len() - 1;
    // Each edge beside an end now starts at the round.
    let mut shorter: HashMap<usize, Vec<usize>> = HashMap::new();
    let beside = (ends.iter())
        .flat_map(|end| [0, 1].map(|k| (end.next[k], end.run[k * across], end.vertex)))
        .chain((seams.iter()).map(|&(x, k)| (x, rails[k][0], edge.vertices[0])));
    for (x, new, corner) in beside {
        {
            let old = shorter.get(&x).unwrap_or(&edges[x].vertices).clone();
            let first = old[0] == corner;
            let mut r = old.clone();
            if !first {
                r.reverse();
            }
            let p = vertices[new];
            let (at, off) = (0..r.len() - 1)
                .map(|i| (i, distance_to(p, vertices[r[i]], vertices[r[i + 1]])))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            if off > 4.0 * tolerance {
                return fail("the round reaches past the face beside it");
            }
            // The end of the edge itself is used up.
            if v3::dist(p, vertices[r[r.len() - 1]]) <= tolerance {
                return fail("the round uses up the edge beside it");
            }
            let mut rest: Vec<usize> = r[at + 1..].to_vec();
            if rest.len() > 1 && v3::dist(p, vertices[rest[0]]) <= 0.1 * tolerance {
                rest.remove(0);
            }
            rest.insert(0, new);
            if !first {
                rest.reverse();
            }
            shorter.insert(x, rest);
        }
    }
    // What each row of vertices becomes, going its own way.
    let mut swap: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
    for (x, new) in &shorter {
        swap.push((edges[*x].vertices.clone(), new.clone()));
    }
    for (k, f) in [fa, fb].into_iter().enumerate() {
        let mut s = swap.clone();
        s.push((edge.vertices.clone(), rails[k].clone()));
        rering(
            &mut faces[f],
            &loops[f],
            &surfaces,
            &vertices,
            &s,
            None,
            tolerance,
        )?;
    }
    for end in &ends {
        if let Some(f) = end.face {
            let given = faces[f].loops.clone().unwrap_or_else(|| loops[f].clone());
            rering(
                &mut faces[f],
                &given,
                &surfaces,
                &vertices,
                &swap,
                Some((end.vertex, &end.run)),
                tolerance,
            )?;
        }
    }
    for (x, new) in shorter {
        edges[x].vertices = new;
    }
    let side = |f: usize| body.faces()[f].surface;
    edges[e] = Edge {
        surfaces: (side(fa), skin),
        vertices: rails[0].clone(),
        closed: edge.closed,
    };
    edges.push(Edge {
        surfaces: (side(fb), skin),
        vertices: rails[1].clone(),
        closed: edge.closed,
    });
    let second = edges.len() - 1;
    faces[fb].edges.iter_mut().for_each(|x| {
        if *x == e {
            *x = second;
        }
    });
    let mut skin_edges = vec![e, second];
    for end in &ends {
        edges.push(Edge {
            surfaces: (end.face.map_or(skin, side), skin),
            vertices: end.run.clone(),
            closed: false,
        });
        skin_edges.push(edges.len() - 1);
        if let Some(f) = end.face {
            faces[f].edges.push(edges.len() - 1);
        }
    }
    // The round's own outline: along the first face, over, back along the
    // second and over again.
    let mut ring: Vec<(usize, [f64; 2])> = Vec::new();
    let uv = |v: usize, k: usize, last: bool| {
        let mut at = strip_uv[&v];
        if edge.closed && last {
            at[1] = 1.0;
        }
        at[0] = k as f64;
        (v, at)
    };
    let n = rails[0].len();
    ring.extend(
        rails[0]
            .iter()
            .enumerate()
            .map(|(i, &v)| uv(v, 0, i == n - 1)),
    );
    if let [_, b] = &ends[..] {
        ring.extend(b.run[1..across].iter().map(|v| (*v, strip_uv[v])));
    }
    let n = rails[1].len();
    ring.extend(
        rails[1]
            .iter()
            .enumerate()
            .rev()
            .map(|(i, &v)| uv(v, 1, i == n - 1)),
    );
    if let [a, _] = &ends[..] {
        ring.extend(a.run[1..across].iter().rev().map(|v| (*v, strip_uv[v])));
    }
    let (vs, uvs): (Vec<usize>, Vec<[f64; 2]>) = ring.into_iter().unzip();
    let mut own = outline(vs, uvs);
    if own.area < 0.0 {
        turn_round(&mut own);
    }
    // Its outside goes on from the first face's.
    let b = middle.1;
    let out = |f: usize, uv: Uv| -> Option<V3> {
        let n = surface(f).normal(uv.0, uv.1)?;
        Some(if body.faces()[f].flipped {
            v3::scale(n, -1.0)
        } else {
            n
        })
    };
    let here = surfaces[skin].normal(0.0, share(middle.0).clamp(0.0, 1.0));
    let (Some(was), Some(is)) = (out(fa, b.uv[0]), here) else {
        return fail("the round has no outside");
    };
    let range = |k: usize| {
        own.uv
            .iter()
            .fold((f64::MAX, f64::MIN), |r, p| (r.0.min(p[k]), r.1.max(p[k])))
    };
    faces.push(Face {
        surface: skin,
        edges: skin_edges,
        flipped: v3::dot(was, is) < 0.0,
        u_range: range(0),
        v_range: range(1),
        u_wraps: false,
        v_wraps: false,
        loops: Some(vec![own]),
    });
    let out = tidy(surfaces, vertices, edges, faces);
    check(body, &out, tolerance)?;
    Ok(out)
}

/// Where along a ring the ball touches the seam of a face.
fn seam_at(
    roll: &Roll,
    from: (f64, Ball),
    k: usize,
    surface: &Surface,
    loops: &[TrimLoop],
    seam: &[usize],
) -> Option<f64> {
    // Which parameter stays the same along it, and at what.
    let (axis, at) = loops.iter().find_map(|l| {
        let n = l.vertices.len();
        (0..n).find_map(|i| {
            let j = (i + 1) % n;
            let on = |w: &[usize]| {
                [(w[0], w[1]), (w[1], w[0])].contains(&(l.vertices[i], l.vertices[j]))
            };
            let (p, q) = (l.uv[i], l.uv[j]);
            let axis = usize::from((p[0] - q[0]).abs() > (p[1] - q[1]).abs());
            seam.windows(2).any(on).then_some((axis, p[axis]))
        })
    })?;
    let (a, b) = surface.closure();
    let round = [a, b][axis]?;
    let off = |b: &Ball| {
        let x = [b.uv[k].0, b.uv[k].1][axis] - at;
        x - round * (x / round).round()
    };
    let (mut s, mut b) = from;
    let n = 256;
    for _ in 0..=n {
        let t = s + roll.long / n as f64;
        let c = roll.walk((s, b), t)?;
        let (x, y) = (off(&b), off(&c));
        // Through nothing, and not through half way round.
        if (x < 0.0) != (y < 0.0) && (x - y).abs() < 0.5 * round {
            let (mut l, mut h, mut k) = (s, t, b);
            for _ in 0..60 {
                let m = 0.5 * (l + h);
                let c = roll.ball(m, &k)?;
                if (off(&c) < 0.0) == (x < 0.0) {
                    (l, k) = (m, c);
                } else {
                    h = m;
                }
            }
            return Some(0.5 * (l + h));
        }
        (s, b) = (t, c);
    }
    None
}

/// Where along the edge a value of the ball goes through 0, nearest `start`.
fn ends_on(
    roll: &Roll,
    from: (f64, Ball),
    start: f64,
    out: f64,
    value: &dyn Fn(&Ball) -> f64,
) -> Option<f64> {
    let (mut s, mut b) = from;
    let mut v = value(&b);
    let mut best: Option<f64> = None;
    let step = 0.1 * roll.radius;
    let last = start + out * 4.0 * roll.radius;
    // Near the end only: a face can come by further in as well.
    let near = start - out * 4.0 * roll.radius;
    if (s - near) * out < 0.0 {
        b = roll.walk((s, b), near)?;
        (s, v) = (near, value(&b));
    }
    while (s - last) * out < 0.0 {
        let Some((t, c)) = ({
            let t = s + out * step;
            match roll.ball(t, &b) {
                Some(c) => Some((t, c)),
                None => {
                    // As far as it goes.
                    let (mut l, mut h, mut k) = (s, t, b);
                    for _ in 0..40 {
                        let m = 0.5 * (l + h);
                        match roll.ball(m, &k) {
                            Some(c) => (l, k) = (m, c),
                            None => h = m,
                        }
                    }
                    (l != s).then_some((l, k))
                }
            }
        }) else {
            break;
        };
        let w = value(&c);
        if v == 0.0 || (v < 0.0) != (w < 0.0) {
            let (mut l, mut h, mut k) = (s, t, b);
            for _ in 0..60 {
                let m = 0.5 * (l + h);
                let Some(c) = roll.ball(m, &k) else { break };
                if (value(&c) < 0.0) == (v < 0.0) {
                    (l, k) = (m, c);
                } else {
                    h = m;
                }
            }
            let at = 0.5 * (l + h);
            if best.is_none_or(|b| (b - start).abs() > (at - start).abs()) {
                best = Some(at);
            }
        }
        (s, b, v) = (t, c, w);
    }
    // Right at the end of a surface it may touch the face and not go through.
    best.or_else(|| (v.abs() <= 0.1 * roll.tolerance).then_some(s))
}

/// The last place along the edge where the ball is still inside.
fn ends_at(
    roll: &Roll,
    from: (f64, Ball),
    start: f64,
    out: f64,
    inside: &dyn Fn(&Ball) -> bool,
) -> Option<f64> {
    let (mut s, mut b) = from;
    if !inside(&b) {
        return None;
    }
    let last = start + out * 4.0 * roll.radius;
    let mut step = 0.1 * roll.radius;
    while step > 1e-9 * roll.radius {
        if (s - last) * out >= 0.0 {
            return None;
        }
        match roll.ball(s + out * step, &b).filter(|c| inside(c)) {
            Some(c) => (s, b) = (s + out * step, c),
            None => step *= 0.5,
        }
    }
    Some(s)
}

/// The surface the ball leaves from `lo` to `hi`, its v going from 0 to 1, and
/// the balls it was made from.
#[allow(clippy::type_complexity)]
fn strip(
    roll: &Roll,
    middle: (f64, Ball),
    lo: f64,
    hi: f64,
    closed: bool,
) -> Result<(NurbsSurface, Vec<(f64, Ball)>), RollError> {
    let stuck = || RollError("the ball gets stuck".into());
    let mut n = 8;
    let mut worst = f64::INFINITY;
    while n <= 512 {
        let at = |i: usize| lo + (hi - lo) * i as f64 / n as f64;
        let mut balls: Vec<(f64, Ball)> = Vec::new();
        let start = roll.walk(middle, lo).ok_or_else(stuck)?;
        let mut last = (lo, start);
        for i in 0..=2 * n {
            let s = lo + (hi - lo) * i as f64 / (2 * n) as f64;
            last = (s, roll.walk(last, s).ok_or_else(stuck)?);
            balls.push(last);
        }
        if closed {
            // Round again it is where it was.
            let (a, b) = (balls[0].1, balls[2 * n].1);
            if v3::dist(a.middle, b.middle) > 0.1 * roll.tolerance {
                return fail("the ball does not come back to where it was");
            }
            balls[2 * n].1 = Ball { uv: b.uv, ..a };
        }
        for w in balls.windows(2) {
            let (_, way) = roll.along(0.5 * (w[0].0 + w[1].0)).ok_or_else(stuck)?;
            for k in 0..2 {
                let on = v3::sub(w[1].1.touch[k], w[0].1.touch[k]);
                if v3::dot(on, way) <= 0.0 {
                    return fail("the ball is too big for a bend along it");
                }
            }
        }
        let arc = |b: &Ball| {
            let (m, w) = b.arc(roll.radius);
            let [p, q] = b.touch;
            let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            NurbsCurve::new(2, knots, &[p, m, q], Some(&[1.0, w, 1.0]))
        };
        let bad = |e: crate::nurbs::NurbsError| RollError(format!("the round is no surface: {e}"));
        let mut sections = Vec::new();
        for i in 0..=n {
            sections.push(arc(&balls[2 * i].1).map_err(bad)?);
        }
        let params: Vec<f64> = (0..=n).map(|i| (at(i) - lo) / (hi - lo)).collect();
        let params: Vec<f64> = params.into_iter().map(|p| p.clamp(0.0, 1.0)).collect();
        let s = loft_at(&sections, &params, 3).map_err(bad)?;
        worst = 0.0;
        for (i, (_, b)) in balls.iter().enumerate() {
            // What is off along the way is no gap, only another pace.
            let near = [i.saturating_sub(1), (i + 1).min(2 * n)].map(|i| balls[i].1.middle);
            let way = v3::normalize(v3::sub(near[1], near[0])).unwrap_or([0.0; 3]);
            for u in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let p = s.point(u, i as f64 / (2 * n) as f64);
                let d = v3::sub(p, b.on(roll.radius, u));
                let d = v3::sub(d, v3::scale(way, v3::dot(d, way)));
                worst = f64::max(worst, v3::norm(d));
            }
        }
        if worst <= 0.25 * roll.tolerance {
            return Ok((s, balls));
        }
        n *= 2;
    }
    fail(format!("the nearest surface found is {worst} off"))
}

/// A face's outlines with rows of vertices changed for others, and the corner
/// at `over` for a row going across it.
fn rering(
    face: &mut Face,
    loops: &[TrimLoop],
    surfaces: &[Surface],
    vertices: &[V3],
    swap: &[(Vec<usize>, Vec<usize>)],
    over: Option<(usize, &Vec<usize>)>,
    tolerance: f64,
) -> Result<(), RollError> {
    let surface = &surfaces[face.surface];
    let mut out: Vec<TrimLoop> = Vec::new();
    let mut ranges: Vec<[f64; 2]> = Vec::new();
    for l in loops {
        let n = l.vertices.len();
        // For each step round the loop, the row it is part of.
        let step = |i: usize| (l.vertices[i], l.vertices[(i + 1) % n]);
        let row = |i: usize| {
            let (a, b) = step(i);
            swap.iter().position(|(old, _)| {
                old.windows(2)
                    .any(|w| (w[0], w[1]) == (a, b) || (w[1], w[0]) == (a, b))
            })
        };
        let of: Vec<Option<usize>> = (0..n).map(row).collect();
        if of.iter().all(Option::is_none) {
            out.push(l.clone());
            ranges.extend(&l.uv);
            continue;
        }
        // Start where a row does.
        let first = (0..n).find(|&i| of[i] != of[(i + n - 1) % n]).unwrap_or(0);
        let mut ring: Vec<(usize, Option<[f64; 2]>)> = Vec::new();
        let mut i = 0;
        while i < n {
            let at = (first + i) % n;
            match of[at] {
                None => {
                    ring.push((l.vertices[at], Some(l.uv[at])));
                    i += 1;
                }
                Some(r) => {
                    let (old, new) = &swap[r];
                    let (a, b) = step(at);
                    let on = old.windows(2).any(|w| (w[0], w[1]) == (a, b));
                    let mut new = new.clone();
                    if !on {
                        new.reverse();
                    }
                    ring.extend(new.iter().map(|v| (*v, None)));
                    while i < n && of[(first + i) % n] == Some(r) {
                        i += 1;
                    }
                }
            }
        }
        // Two rows that met at the corner have the round between them now.
        if let Some((_, run)) = over {
            let (p, q) = (run[0], run[run.len() - 1]);
            let m = ring.len();
            for i in 0..m {
                let (a, b) = (ring[i].0, ring[(i + 1) % m].0);
                let mut row = match (a, b) {
                    (a, b) if (a, b) == (p, q) => run[1..run.len() - 1].to_vec(),
                    (a, b) if (b, a) == (p, q) => {
                        run[1..run.len() - 1].iter().rev().copied().collect()
                    }
                    _ => continue,
                };
                let tail = ring.split_off(i + 1);
                ring.extend(row.drain(..).map(|v| (v, None)));
                ring.extend(tail);
                break;
            }
        }
        ring.dedup_by(|a, b| a.0 == b.0);
        while ring.len() > 1 && ring[0].0 == ring[ring.len() - 1].0 && !l_wraps(l) {
            ring.pop();
        }
        // The new ones' parameters, each beside the last.
        let mut near = (ring.iter().rev().find_map(|r| r.1))
            .or_else(|| l.uv.get(first).copied())
            .unwrap_or_default();
        let mut uv = Vec::with_capacity(ring.len());
        for (v, at) in &ring {
            let p = match at {
                Some(p) => *p,
                None => {
                    let q = vertices[*v];
                    let lost = || RollError("the round leaves the face beside it".into());
                    let (u, w) = match surface.period() {
                        (None, None) => {
                            let s = (near[0], near[1]);
                            let at = surface.invert_beside(q, s).ok_or_else(lost)?;
                            surface.seam_near(q, at, s)
                        }
                        _ => surface
                            .invert_near(q, (near[0], near[1]))
                            .ok_or_else(lost)?,
                    };
                    if v3::dist(surface.point(u, w), q) > 4.0 * tolerance {
                        return fail("a face beside it ends before the round does");
                    }
                    [u, w]
                }
            };
            near = p;
            uv.push(p);
        }
        ranges.extend(&uv);
        let vs: Vec<usize> = ring.iter().map(|r| r.0).collect();
        let area = (0..uv.len())
            .map(|i| {
                let (a, b) = (uv[i], uv[(i + 1) % uv.len()]);
                a[0] * b[1] - a[1] * b[0]
            })
            .sum::<f64>()
            / 2.0;
        if !l_wraps(l) && (area > 0.0) != (l.area > 0.0) {
            return fail("the round uses up the face beside it");
        }
        out.push(TrimLoop {
            vertices: vs,
            uv,
            area,
        });
    }
    let of = |k: usize| {
        let all = ranges.iter().map(|p| p[k]);
        all.fold((f64::MAX, f64::MIN), |r, x| (r.0.min(x), r.1.max(x)))
    };
    let bounded = out.iter().any(|l| l.is_outer());
    if face.loops.is_some() || bounded {
        face.loops = Some(out);
        (face.u_range, face.v_range) = (of(0), of(1));
    } else {
        // Between rims that go all the way round it.
        if !face.u_wraps {
            face.u_range = of(0);
        }
        if !face.v_wraps {
            face.v_range = of(1);
        }
    }
    Ok(())
}

/// Whether a loop goes round its surface rather than round a region of it.
fn l_wraps(l: &TrimLoop) -> bool {
    l.is_degenerate()
}

/// A body without the vertices that nothing uses.
fn tidy(
    surfaces: Vec<Surface>,
    vertices: Vec<V3>,
    mut edges: Vec<Edge>,
    mut faces: Vec<Face>,
) -> Body {
    let mut name = vec![usize::MAX; vertices.len()];
    let mut kept = Vec::new();
    let mut new = |v: &mut usize| {
        if name[*v] == usize::MAX {
            name[*v] = kept.len();
            kept.push(vertices[*v]);
        }
        *v = name[*v];
    };
    edges
        .iter_mut()
        .flat_map(|e| &mut e.vertices)
        .for_each(&mut new);
    let loops = faces.iter_mut().filter_map(|f| f.loops.as_mut()).flatten();
    loops.flat_map(|l| &mut l.vertices).for_each(&mut new);
    Body::from_parts(surfaces, kept, edges, faces)
}

/// Whether the result is as closed as what it was made from, its edges where
/// they say, and its faces whole.
fn check(was: &Body, is: &Body, tolerance: f64) -> Result<(), RollError> {
    let open = |b: &Body| b.defects(2.0 * tolerance).len();
    if open(was) == 0 && !is.is_valid_solid(2.0 * tolerance) {
        return fail("the solid does not close round it");
    }
    let (_, before) = was.tessellate(tolerance);
    let (_, after) = is.tessellate(tolerance);
    if before.boundary_edges == 0 && after.boundary_edges > 0 {
        return fail("a face beside it cannot be filled any more");
    }
    if after.carried_through > before.carried_through {
        return fail("a face beside it cannot be filled any more");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::fuse::enclose::enclose;
    use super::super::{sew, SewOptions};
    use super::*;
    use crate::nurbs::construct::{interpolate, plane};

    const TOL: f64 = 1e-3;

    fn edge_where(b: &Body, on: impl Fn(V3) -> bool) -> usize {
        (0..b.edges().len())
            .find(|&e| b.edges()[e].vertices.iter().all(|&v| on(b.vertices()[v])))
            .unwrap()
    }

    fn volume(b: &Body) -> f64 {
        crate::cad::mass(b, TOL).unwrap().volume
    }

    fn wavy(height: f64) -> NurbsSurface {
        let wave = |y: f64| {
            let p: Vec<V3> = (0..17)
                .map(|i| {
                    let x = i as f64 * 0.5 - 4.0;
                    [x, y, height * (x * 0.9 + 0.4 * y).sin() + 0.05 * y * y]
                })
                .collect();
            interpolate(&p, false).unwrap().0
        };
        crate::nurbs::loft(&[-4.0, -2.0, 0.0, 2.0, 4.0].map(wave), 3).unwrap()
    }

    fn block(height: f64) -> Body {
        let side = |o: V3, u: V3| Body::sheet(&plane(o, u, [0.0, 0.0, 7.0]), TOL);
        let sheets = [
            Body::sheet(&wavy(height), TOL),
            Body::sheet(
                &plane([-5.0, -5.0, -3.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]),
                TOL,
            ),
            side([-3.0, -4.0, -4.0], [0.0, 8.0, 0.0]),
            side([3.0, -4.0, -4.0], [0.0, 8.0, 0.0]),
            side([-4.0, -3.0, -4.0], [8.0, 0.0, 0.0]),
            side([-4.0, 3.0, -4.0], [8.0, 0.0, 0.0]),
        ];
        enclose(&sheets, TOL).unwrap().solid().unwrap()
    }

    #[test]
    fn a_straight_edge_is_a_quarter_pipe() {
        let cube = Body::cuboid([2.0, 2.0, 2.0]);
        let was = volume(&cube);
        for e in 0..12 {
            let b = cube.roll(&[e], 0.4, TOL).unwrap();
            let off = (1.0 - std::f64::consts::FRAC_PI_4) * 0.16 * 2.0;
            assert!((was - volume(&b) - off).abs() < 2e-3, "{}", volume(&b));
        }
    }

    #[test]
    fn a_wavy_top_is_rounded_to_its_sides() {
        let b = block(0.3);
        let front = edge_where(&b, |p| (p[1] + 3.0).abs() < 1e-2 && p[2] > -2.0);
        let was = volume(&b);
        let r = b.roll(&[front], 0.4, TOL).unwrap();
        assert!(r.is_valid_solid(2.0 * TOL));
        let off = was - volume(&r);
        // About a corner's worth along six, the top leaning a little.
        assert!(off > 0.1 && off < 0.4, "{off}");
        // Round: every place on it is as far from the nearest of the way.
        let skin = r.faces().last().unwrap();
        let s = &r.surfaces()[skin.surface];
        let top = &b.surfaces()[b.faces()[(0..6)
            .find(|&f| matches!(b.surfaces()[b.faces()[f].surface], Surface::Nurbs(_)))
            .unwrap()]
        .surface];
        for i in 1..10 {
            let v = i as f64 / 10.0;
            let n = [0.0, 1.0].map(|u| (s.point(u, v), s.normal(u, v).unwrap()));
            // Tangent to the top along one side and the front along the other.
            let on_top = n.iter().find(|p| (p.0[1] + 3.0).abs() > 1e-2).unwrap();
            let (at, d, m) = top.foot(on_top.0, None).unwrap();
            assert!(d.abs() < TOL && at.0.is_finite());
            assert!(v3::dot(m.unwrap(), on_top.1).abs() > 0.9999);
            let on_side = n.iter().find(|p| (p.0[1] + 3.0).abs() < 1e-2).unwrap();
            assert!(on_side.1[1].abs() > 0.9999);
        }
        // Another edge of the same top after it, that does not touch the first.
        let back = edge_where(&r, |p| (p[1] - 3.0).abs() < 1e-2 && p[2] > -2.0);
        let two = r.roll(&[back], 0.25, TOL).unwrap();
        assert_eq!(two.faces().len(), 8);
        // Too big a ball says so.
        assert!(b.roll(&[front], 9.0, TOL).is_err());
    }

    #[test]
    fn a_ring_is_rounded_all_the_way() {
        // A post out of a wavy floor, where the cut has no flat or round side.
        let floor = block(0.2);
        let post = Body::cylinder([0.2, 0.1, -1.0], [0.0, 0.0, 1.0], 0.8, 4.0);
        let all = crate::brep::fuse::general(&floor, &post, crate::brep::BooleanOp::Union, TOL)
            .unwrap()
            .unwrap();
        let foot = (0..all.edges().len())
            .find(|&e| {
                let r = &all.edges()[e];
                r.closed
                    && r.vertices.iter().all(|&v| {
                        let p = all.vertices()[v];
                        ((p[0] - 0.2).hypot(p[1] - 0.1) - 0.8).abs() < 1e-2 && p[2] < 2.0
                    })
            })
            .unwrap();
        let was = volume(&all);
        let r = all.roll(&[foot], 0.3, TOL).unwrap();
        assert!(r.is_valid_solid(2.0 * TOL));
        let more = volume(&r) - was;
        assert!(more > 0.08 && more < 0.16, "{more}");
    }

    #[test]
    fn open_sheets_are_rounded_to_their_sides() {
        let a = Body::sheet(&plane([0.0; 3], [4.0, 0.0, 0.0], [0.0, 3.0, 0.0]), TOL);
        let b = Body::sheet(&plane([0.0; 3], [4.0, 0.0, 0.0], [0.0, 0.5, 3.0]), TOL);
        let both = sew(&[a, b], &SewOptions::within(TOL)).unwrap().body;
        let e = edge_where(&both, |p| p[1].abs() < 1e-9 && p[2].abs() < 1e-9);
        let r = both.roll(&[e], 0.5, TOL).unwrap();
        assert_eq!(r.faces().len(), 3);
        let (g, _) = r.tessellate(TOL);
        for p in g.positions().unwrap() {
            assert!(p.x > -1e-4 && p.x < 4.0001);
            assert!(p.y.hypot(p.z) > 0.1);
        }
    }
}
