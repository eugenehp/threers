//! Sheets with a thickness, and solids or sheets moved out all over.

use super::reshape::{edge_faces, moved_out, size_of, step_uv};
use super::snap::{circle_of, triangles};
use super::CadError;
use crate::brep::body::{Edge, Face};
use crate::brep::sew::outline;
use crate::brep::{sew, Body, SewOptions, Surface};
use crate::geometries::quad_remesh::Tree;
use crate::math::Matrix4;
use crate::nurbs::construct::ruled;
use crate::nurbs::{v3, NurbsCurve, V3};

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

/// A body moved `distance` out along its faces, in where that is negative. A
/// sheet stays one, and goes the way its faces look.
///
/// Flat and round faces stay what they are and the others are within
/// `tolerance`. Where faces met at an edge they are drawn out or cut back to
/// meet again. One that would turn over, or run into another, is an error.
pub fn offset_body(body: &Body, distance: f64, tolerance: f64) -> Result<Body, CadError> {
    if !(tolerance > 0.0 && tolerance.is_finite() && distance.is_finite()) {
        return fail("the distance and the tolerance have to be numbers above 0");
    }
    if body.faces().is_empty() {
        return fail("there is no face to move");
    }
    if distance == 0.0 {
        return Ok(body.clone());
    }
    let out = moved_out(body, distance, tolerance)?;
    // Whatever is nearer to where it came from than it was moved went past
    // something.
    let mesh = |b: &Body| -> Vec<[V3; 3]> {
        let mut b = b.clone();
        b.refine_edges(tolerance);
        let (mesh, _) = b.tessellate(tolerance);
        let all = triangles(&mesh, &Matrix4::identity());
        all.iter().map(|(t, _)| *t).collect()
    };
    let from = Tree::new(mesh(body));
    let least = 0.98 * distance.abs() - 8.0 * tolerance;
    for t in mesh(&out) {
        let middle = v3::scale(v3::add(t[0], v3::add(t[1], t[2])), 1.0 / 3.0);
        for p in [middle, t[0], t[1], t[2]] {
            if from.nearest(p).is_some_and(|q| v3::dist(p, q) < least) {
                return fail(format!("it runs into itself at {p:.3?}"));
            }
        }
    }
    Ok(out)
}

/// A solid from a sheet of faces, `front` thick on the side they look to and
/// `back` on the other. Its edges are closed straight across.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{mass, thicken};
/// use threers::nurbs::construct::{arc, extrude};
///
/// // A quarter of a pipe, 2 long, its wall 0.5 thick outside a radius of 3.
/// let quarter = arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 3.0, 0.0, 1.5708);
/// let sheet = Body::sheet(&extrude(&quarter, [0.0, 0.0, 2.0]), 1e-3);
/// let wall = thicken(&sheet, 0.5, 0.0, 1e-3)?;
/// let right = 1.5708 / 2.0 * (3.5 * 3.5 - 3.0 * 3.0) * 2.0;
/// assert!((mass(&wall, 1e-3).unwrap().volume - right).abs() < 0.01);
/// # Ok::<(), threers::cad::CadError>(())
/// ```
pub fn thicken(sheet: &Body, front: f64, back: f64, tolerance: f64) -> Result<Body, CadError> {
    if !(front >= 0.0 && back >= 0.0 && front + back > 0.0) {
        return fail("the thickness is not above 0");
    }
    let uses = edge_faces(sheet);
    let open: Vec<usize> = (0..uses.len()).filter(|&e| uses[e].len() == 1).collect();
    if open.is_empty() && !sheet.faces().is_empty() {
        return fail("it is closed all round, and is a solid: hollow that out instead");
    }
    if front + back < 10.0 * tolerance {
        return fail("the thickness is lost in the tolerance");
    }
    // Its sides follow its ends, so those are wanted finer than it is.
    let sheet = &with_fine_ends(sheet, &open, [front, -back], 0.1 * tolerance);
    let top = offset_body(sheet, front, tolerance)?;
    let bottom = offset_body(sheet, -back, tolerance)?;
    let size = size_of(sheet.vertices()).max(front + back);
    let mut parts = vec![top.clone(), bottom.clone()];
    for e in open {
        // What follows the edge was there before, and is on both by the same
        // number.
        let of = &sheet.edges()[e];
        parts.push(wall(of, &bottom, &top, e, size, tolerance)?);
    }
    let why = |e: crate::brep::SewError| CadError(format!("the sides do not close it: {e}"));
    // Its points are the same ones, and between them a side is as near.
    let options = SewOptions::within(0.1 * tolerance);
    let out = sew(&parts, &options).and_then(|s| s.solid()).map_err(why)?;
    match out.defects(tolerance).first() {
        Some(d) => fail(format!("the solid does not close: {d:?}")),
        None => Ok(out),
    }
}

/// More points along the open edges of freeform faces, on them: as many as
/// they need there and as far out as `both`.
fn with_fine_ends(sheet: &Body, open: &[usize], both: [f64; 2], tolerance: f64) -> Body {
    let mut sheet = sheet.clone();
    sheet.refine_edges(tolerance);
    let surfaces = sheet.surfaces().to_vec();
    let mut vertices = sheet.vertices().to_vec();
    let mut edges = sheet.edges().to_vec();
    let mut faces = sheet.faces().to_vec();
    for &e in open {
        let Some(f) = faces.iter_mut().find(|f| f.edges.contains(&e)) else {
            continue;
        };
        let Surface::Nurbs(s) = &surfaces[f.surface] else {
            continue;
        };
        let side = if f.flipped { -1.0 } else { 1.0 };
        let mut run = vec![edges[e].vertices[0]];
        for w in edges[e].vertices.windows(2) {
            if let Some([p, q]) = step_uv(f, w) {
                let on = |t: f64| [0, 1].map(|k| p[k] + (q[k] - p[k]) * t);
                let at = |t: f64| {
                    let [u, v] = on(t);
                    let (p, n) = (s.point(u, v), s.normal(u, v).unwrap_or([0.0; 3]));
                    [0.0, both[0] * side, both[1] * side].map(|d| v3::add(p, v3::scale(n, d)))
                };
                let mut n = 1;
                while n < 256
                    && (0..n).any(|i| {
                        let t = |k: f64| at((i as f64 + k) / n as f64);
                        let (a, b, c) = (t(0.0), t(0.5), t(1.0));
                        (0..3).any(|k| {
                            let mid = v3::scale(v3::add(a[k], c[k]), 0.5);
                            v3::dist(mid, b[k]) > tolerance
                        })
                    })
                {
                    n *= 2;
                }
                let first = vertices.len();
                let uv: Vec<[f64; 2]> = (1..n).map(|i| on(i as f64 / n as f64)).collect();
                vertices.extend(uv.iter().map(|c| s.point(c[0], c[1])));
                let ids: Vec<usize> = (first..vertices.len()).collect();
                run.extend(&ids);
                for l in f.loops.iter_mut().flatten() {
                    let m = l.vertices.len();
                    let step = |i: usize| [l.vertices[i], l.vertices[(i + 1) % m]];
                    let forth = (0..m).find(|&i| step(i) == [w[0], w[1]]);
                    let back = (0..m).find(|&i| step(i) == [w[1], w[0]]);
                    let Some(i) = forth.or(back) else { continue };
                    let mut add: Vec<(usize, [f64; 2])> =
                        ids.iter().copied().zip(uv.clone()).collect();
                    if forth.is_none() {
                        add.reverse();
                    }
                    l.vertices.splice(i + 1..i + 1, add.iter().map(|a| a.0));
                    l.uv.splice(i + 1..i + 1, add.iter().map(|a| a.1));
                    break;
                }
            }
            run.push(w[1]);
        }
        edges[e].vertices = run;
    }
    Body::from_parts(surfaces, vertices, edges, faces)
}

/// The side along an edge, between where it is on one sheet and the other.
fn wall(
    of: &Edge,
    low: &Body,
    high: &Body,
    edge: usize,
    size: f64,
    tolerance: f64,
) -> Result<Body, CadError> {
    // Each run, and the place of every point of it along the edge: those that
    // were there at how far along it they were, and those added between two.
    let base: Vec<V3> = of.vertices.iter().map(|&v| low.vertices()[v]).collect();
    let mut along = vec![0.0];
    for w in base.windows(2) {
        along.push(along.last().unwrap() + v3::dist(w[0], w[1]));
    }
    let total = *along.last().unwrap();
    if total <= 0.0 {
        return fail("an edge has no length");
    }
    along.iter_mut().for_each(|a| *a /= total);
    let run = |b: &Body| -> (Vec<V3>, Vec<f64>) {
        let e = &b.edges()[edge].vertices;
        let points: Vec<V3> = e.iter().map(|&v| b.vertices()[v]).collect();
        let mut at = vec![0.0; e.len()];
        let (mut from, mut k) = (0, 0);
        for (i, &v) in e.iter().enumerate().skip(1) {
            if v != of.vertices[k + 1] {
                continue;
            }
            let far = |j: usize| v3::dist(points[j - 1], points[j]);
            let whole: f64 = (from + 1..=i).map(far).sum();
            let mut run = 0.0;
            for (j, at) in at.iter_mut().enumerate().take(i + 1).skip(from + 1) {
                run += far(j);
                *at = along[k] + (along[k + 1] - along[k]) * (run / whole.max(1e-300)).min(1.0);
            }
            (from, k) = (i, k + 1);
        }
        (points, at)
    };
    let ((a, ta), (b, tb)) = (run(low), run(high));

    let closed = of.closed;
    let surface = flat(&a, &b, size)
        .or_else(|| round(&a, &b, size))
        .map_or_else(
            || {
                let there: Vec<V3> = of.vertices.iter().map(|&v| high.vertices()[v]).collect();
                let one = through(&base, &along, closed);
                let two = through(&there, &along, closed);
                let made = one.and_then(|one| ruled(&one, &two?));
                made.map(Surface::nurbs)
                    .map_err(|e| CadError(e.to_string()))
            },
            Ok,
        )?;

    let mut vertices = a.clone();
    let (na, nb) = (a.len(), b.len());
    vertices.extend(&b);
    let ring = |from: usize, n: usize| -> Vec<usize> {
        let mut r: Vec<usize> = (from..from + n).collect();
        if closed {
            r[n - 1] = from;
        }
        r
    };
    let rim = |v: Vec<usize>| Edge {
        surfaces: (0, 0),
        closed,
        vertices: v,
    };
    let (ra, rb) = (ring(0, na), ring(na, nb));
    let mut edges = vec![rim(ra.clone()), rim(rb.clone())];
    let plain = |edges: Vec<usize>, u: (f64, f64), v: (f64, f64)| Face {
        surface: 0,
        edges,
        flipped: false,
        u_range: u,
        v_range: v,
        u_wraps: false,
        v_wraps: false,
        loops: None,
    };
    let side = |edges: &mut Vec<Edge>, p: usize, q: usize| {
        edges.push(Edge {
            surfaces: (0, 0),
            vertices: vec![p, q],
            closed: false,
        });
        edges.len() - 1
    };
    let face = match &surface {
        Surface::Plane { .. } if closed => plain(vec![0, 1], (0.0, 0.0), (0.0, 0.0)),
        Surface::Plane { .. } => {
            let s = side(&mut edges, 0, na);
            let t = side(&mut edges, na - 1, na + nb - 1);
            plain(vec![0, t, 1, s], (0.0, 0.0), (0.0, 0.0))
        }
        Surface::Cylinder { .. } if closed => {
            let height = |p: V3| surface.invert(p).map_or(0.0, |p| p.1);
            let (p, q) = (height(a[0]), height(b[0]));
            let mut f = plain(
                vec![0, 1],
                (0.0, std::f64::consts::TAU),
                (p.min(q), p.max(q)),
            );
            f.u_wraps = true;
            f
        }
        _ => {
            // Along the one, up, back along the other, and down.
            let s = side(&mut edges, 0, na);
            let t = if closed {
                s
            } else {
                side(&mut edges, na - 1, na + nb - 1)
            };
            let mut vertices = ra.clone();
            vertices.extend(rb.iter().rev());
            let uv: Vec<[f64; 2]> = match &surface {
                Surface::Nurbs(n) => {
                    let at = |t: f64, v: f64| <[f64; 2]>::from(n.param_at(t, v));
                    let up = ta.iter().map(|&t| at(t, 0.0));
                    up.chain(tb.iter().rev().map(|&t| at(t, 1.0))).collect()
                }
                _ => {
                    let mut near = surface.invert(a[a.len() / 2]).unwrap_or((0.0, 0.0));
                    let points: Vec<V3> = a.iter().chain(b.iter().rev()).copied().collect();
                    let mut out = vec![[0.0; 2]; points.len()];
                    // From the middle both ways, for a turn of up to a whole
                    // one to stay in one piece.
                    let start = a.len() / 2;
                    for i in (0..start).rev().chain(start..points.len()) {
                        if i == start {
                            near = surface.invert(points[start]).unwrap_or(near);
                        }
                        near = surface.invert_near(points[i], near).unwrap_or(near);
                        out[i] = [near.0, near.1];
                    }
                    out
                }
            };
            let span = |k: usize| {
                let all = uv.iter().map(|p| p[k]);
                all.fold((f64::MAX, f64::MIN), |r, c| (r.0.min(c), r.1.max(c)))
            };
            let (u, v) = (span(0), span(1));
            let mut f = plain(vec![0, t, 1, s], u, v);
            let mut ring = outline(vertices, uv);
            if ring.area < 0.0 {
                ring.vertices.reverse();
                ring.uv.reverse();
                ring.area = -ring.area;
            }
            f.loops = Some(vec![ring]);
            f
        }
    };
    let out = Body::from_parts(vec![surface], vertices, edges, vec![face]);
    // A side between edges that turn a lot is not where they say.
    for p in out.vertices() {
        let off = out.surfaces()[0].distance(*p);
        if off > tolerance {
            return fail(format!(
                "a side is {off:.4} off at {p:.3?}; its edge is too coarse"
            ));
        }
    }
    Ok(out)
}

/// The plane that all of a side is in.
fn flat(a: &[V3], b: &[V3], size: f64) -> Option<Surface> {
    let all = || a.iter().chain(b);
    let far = |from: V3| {
        all()
            .copied()
            .max_by(|p, q| v3::dist(*p, from).total_cmp(&v3::dist(*q, from)))
    };
    let p = a[0];
    let x = v3::normalize(v3::sub(far(p)?, p))?;
    let off = |q: V3| {
        let d = v3::sub(q, p);
        v3::sub(d, v3::scale(x, v3::dot(d, x)))
    };
    let widest = all()
        .map(|q| off(*q))
        .max_by(|p, q| v3::norm(*p).total_cmp(&v3::norm(*q)))?;
    let n = v3::normalize(v3::cross(x, widest))?;
    let within = 1e-8 * size;
    all()
        .all(|q| v3::dot(v3::sub(*q, p), n).abs() <= within)
        .then(|| Surface::plane(p, n))
}

/// The cylinder that both of its runs go round square to it.
fn round(a: &[V3], b: &[V3], size: f64) -> Option<Surface> {
    let within = 1e-7 * size;
    if a.len() < 4 || b.len() < 4 {
        return None;
    }
    let (c, n, r) = circle_of(a, within)?;
    let (d, m, s) = circle_of(b, within)?;
    let up = v3::sub(d, c);
    let aside = v3::sub(up, v3::scale(n, v3::dot(up, n)));
    let same =
        (r - s).abs() <= within && v3::norm(v3::cross(n, m)) <= 1e-7 && v3::norm(aside) <= within;
    // Its seam where the runs begin.
    same.then(|| Surface::cylinder(c, n, r).with_x_dir(v3::sub(a[0], c)))
}

/// A smooth curve through points at the parameters given, each tangent that
/// of the parabola through a point and its neighbours.
fn through(p: &[V3], t: &[f64], closed: bool) -> Result<NurbsCurve, crate::nurbs::NurbsError> {
    let n = p.len();
    if n == 2 {
        return NurbsCurve::new(1, vec![t[0], t[0], t[1], t[1]], p, None);
    }
    let slope = |i: usize| v3::scale(v3::sub(p[i + 1], p[i]), 1.0 / (t[i + 1] - t[i]));
    // Weighted by the other span, as a parabola's is.
    let mid = |i: usize, j: usize| {
        let (h, k) = (t[i + 1] - t[i], t[j + 1] - t[j]);
        v3::scale(
            v3::add(v3::scale(slope(i), k), v3::scale(slope(j), h)),
            1.0 / (h + k),
        )
    };
    let tangent = |i: usize| -> V3 {
        let end = |a: V3, b: V3| v3::sub(v3::scale(a, 2.0), b);
        if (i == 0 || i == n - 1) && closed {
            mid(n - 2, 0)
        } else if i == 0 {
            end(slope(0), mid(0, 1))
        } else if i == n - 1 {
            end(slope(n - 2), mid(n - 3, n - 2))
        } else {
            mid(i - 1, i)
        }
    };
    let mut control = vec![p[0]];
    let mut knots = vec![t[0]; 4];
    for i in 0..n - 1 {
        let h = (t[i + 1] - t[i]) / 3.0;
        control.push(v3::add(p[i], v3::scale(tangent(i), h)));
        control.push(v3::sub(p[i + 1], v3::scale(tangent(i + 1), h)));
        control.push(p[i + 1]);
        knots.extend([t[i + 1]; 3]);
    }
    knots.push(t[n - 1]);
    NurbsCurve::new(3, knots, &control, None)
}
