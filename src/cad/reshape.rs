//! Changing a solid by its faces: moving them, leaning them, hollowing it out.
//!
//! All three put new surfaces under the faces there are and work out again
//! where the edges and corners between them run. The solid keeps its faces
//! and edges, by the same numbers, so what refers to one still does.

use super::build::{check_apart, side_round, state_loops, Frame};
use super::CadError;
use crate::brep::body::{Edge, Face, TrimLoop};
use crate::brep::{Body, BooleanOp, Surface};
use crate::nurbs::{v3, V3};
use std::collections::{BTreeSet, HashMap};

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

pub(super) fn size_of(points: &[V3]) -> f64 {
    let mut size: f64 = 0.0;
    for k in 0..3 {
        let (lo, hi) = points
            .iter()
            .fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[k]), a.1.max(p[k])));
        size = size.max(hi - lo);
    }
    size
}

/// Each edge's faces: two, or one twice where it meets itself.
pub(super) fn edge_faces(body: &Body) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); body.edges().len()];
    for (i, f) in body.faces().iter().enumerate() {
        for &e in &f.edges {
            out[e].push(i);
        }
    }
    out
}

/// A surface moved `d` along its own normal. `None` where nothing is left.
fn offset(s: &Surface, d: f64) -> Option<Surface> {
    let mut s = s.clone();
    match &mut s {
        Surface::Plane { origin, normal, .. } => *origin = v3::add(*origin, v3::scale(*normal, d)),
        Surface::Cylinder { radius, .. } | Surface::Sphere { radius, .. } => {
            *radius += d;
            if *radius <= 0.0 {
                return None;
            }
        }
        Surface::Cone {
            apex,
            axis,
            half_angle,
            ..
        } => *apex = v3::sub(*apex, v3::scale(*axis, d / half_angle.sin())),
        Surface::Torus { minor, .. } => {
            *minor += d;
            if *minor <= 0.0 {
                return None;
            }
        }
        Surface::Nurbs(_) if d == 0.0 => {}
        Surface::Nurbs(_) => return None,
    }
    Some(s)
}

/// The least movement that puts `p` on every surface, a few times over.
/// `None` where they have no point in common there.
///
/// Two that lean less than `flat` against each other there are taken to
/// touch.
fn settle(mut p: V3, on: &[&Surface], within: f64, flat: f64) -> Option<V3> {
    let far = |p: V3| on.iter().map(|s| s.distance(p)).fold(0.0, f64::max);
    for _ in 0..40 {
        if far(p) <= within * 1e-3 {
            return Some(p);
        }
        // Gram–Schmidt over the normals: one that adds no direction, as where
        // two surfaces touch, is met by meeting the other.
        let mut basis: Vec<(V3, f64)> = Vec::new();
        for s in on {
            let (_, d, n) = s.foot(p, None)?;
            let (mut n, mut r) = (n?, -d);
            for (b, br) in &basis {
                let along = v3::dot(n, *b);
                n = v3::sub(n, v3::scale(*b, along));
                r -= along * br;
            }
            let l = v3::norm(n);
            if l > flat {
                basis.push((v3::scale(n, 1.0 / l), r / l));
            }
        }
        for (b, r) in basis {
            p = v3::add(p, v3::scale(b, r));
        }
    }
    (far(p) <= within).then_some(p)
}

/// Puts `surface(face, share)` under every face, taking the edges and corners
/// along as the share goes from 0 to 1.
fn rebuild(
    body: &Body,
    surface: &dyn Fn(usize, f64) -> Option<Surface>,
    tolerance: f64,
) -> Result<Body, CadError> {
    let within = 1e-9 * size_of(body.vertices());
    let out = carry(body, surface, tolerance, 8, (within, 1e-6), &HashMap::new())?;
    if let Some(d) = out.defects(tolerance).first() {
        return fail(format!("the solid does not close: {d:?}"));
    }
    Ok(out)
}

/// The same in so many steps, for a sheet too: whether it closes is not
/// looked at. Its faces need only meet within the first of `near`, and touch
/// where they lean less than the second. A vertex in `known` goes there.
fn carry(
    body: &Body,
    surface: &dyn Fn(usize, f64) -> Option<Surface>,
    tolerance: f64,
    steps: usize,
    (within, flat): (f64, f64),
    known: &HashMap<usize, V3>,
) -> Result<Body, CadError> {
    let faces_of = edge_faces(body);
    // Every vertex's faces, and whether an edge ends at it.
    let mut on: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); body.vertices().len()];
    let mut corner = vec![false; on.len()];
    for (e, f) in body.edges().iter().zip(&faces_of) {
        for &v in &e.vertices {
            on[v].extend(f);
        }
        if !e.closed {
            for v in [e.vertices.first(), e.vertices.last()]
                .into_iter()
                .flatten()
            {
                corner[*v] = true;
            }
        }
    }
    let gone = || CadError("a face has nowhere to go".into());
    let mut at = body.vertices().to_vec();
    let mut surfaces: Vec<Surface> = Vec::new();
    for step in 1..=steps {
        let share = step as f64 / steps as f64;
        surfaces = (0..body.faces().len())
            .map(|f| surface(f, share))
            .collect::<Option<_>>()
            .ok_or_else(gone)?;
        let onto = |v: usize, p: V3| {
            if let Some(p) = known.get(&v) {
                return Ok(*p);
            }
            let s: Vec<&Surface> = on[v].iter().map(|&f| &surfaces[f]).collect();
            settle(p, &s, within, flat).ok_or_else(|| {
                let freeform = on[v].len() > 1 && s.iter().any(|s| matches!(s, Surface::Nurbs(_)));
                CadError(match freeform {
                    true => "there is a crease beside a freeform face, which ends there".into(),
                    false => "faces that met no longer do".into(),
                })
            })
        };
        let before = at.clone();
        for v in (0..at.len()).filter(|&v| corner[v]) {
            at[v] = onto(v, before[v])?;
        }
        for e in body.edges() {
            let (first, last) = (e.vertices[0], *e.vertices.last().unwrap());
            let (d0, d1) = if e.closed {
                ([0.0; 3], [0.0; 3])
            } else {
                (
                    v3::sub(at[first], before[first]),
                    v3::sub(at[last], before[last]),
                )
            };
            let mut along = vec![0.0];
            for w in e.vertices.windows(2) {
                along.push(along.last().unwrap() + v3::dist(before[w[0]], before[w[1]]));
            }
            let total = along.last().unwrap().max(f64::MIN_POSITIVE);
            for (&v, a) in e.vertices.iter().zip(&along) {
                if !corner[v] {
                    let t = a / total;
                    let moved = v3::add(v3::scale(d0, 1.0 - t), v3::scale(d1, t));
                    at[v] = onto(v, v3::add(before[v], moved))?;
                }
            }
        }
    }
    // An edge that turned round ran out on the way.
    for e in body.edges() {
        for w in e.vertices.windows(2) {
            let was = v3::sub(body.vertices()[w[1]], body.vertices()[w[0]]);
            let is = v3::sub(at[w[1]], at[w[0]]);
            if v3::dot(was, is) <= 0.0 {
                return fail("an edge is used up");
            }
        }
    }

    // Points where an edge that grew needs more of them.
    let mut edges: Vec<Edge> = body.edges().to_vec();
    let mut between: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (e, f) in edges.iter_mut().zip(&faces_of) {
        let pair: Vec<&Surface> = f.iter().map(|&f| &surfaces[f]).collect();
        let mut v = vec![e.vertices[0]];
        for w in e.vertices.windows(2) {
            // The end of a freeform sheet runs along its own parameters.
            let rim = match (&f[..], &pair[..]) {
                ([f], [Surface::Nurbs(s)]) => step_uv(&body.faces()[*f], w).map(|uv| (s, uv)),
                _ => None,
            };
            if let Some((s, [p, q])) = rim {
                let on = |t: f64| s.point(p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t);
                let mut n = 1;
                while n < 256
                    && (0..n).any(|i| {
                        let t = |k: f64| (i as f64 + k) / n as f64;
                        let mid = v3::scale(v3::add(on(t(0.0)), on(t(1.0))), 0.5);
                        v3::dist(mid, on(t(0.5))) > tolerance
                    })
                {
                    n *= 2;
                }
                let first = at.len();
                at.extend((1..n).map(|i| on(i as f64 / n as f64)));
                let ids: Vec<usize> = (first..at.len()).collect();
                v.extend(&ids);
                v.push(w[1]);
                if !ids.is_empty() {
                    between.insert((w[0], w[1]), ids);
                }
                continue;
            }
            let mut fresh = vec![at[w[0]], at[w[1]]];
            for _ in 0..10 {
                let mut next = vec![fresh[0]];
                let mut grew = false;
                for q in fresh.windows(2) {
                    let mid = v3::scale(v3::add(q[0], q[1]), 0.5);
                    if let Some(m) = settle(mid, &pair, within, flat)
                        && v3::dist(m, mid) > tolerance
                    {
                        next.push(m);
                        grew = true;
                    }
                    next.push(q[1]);
                }
                fresh = next;
                if !grew {
                    break;
                }
            }
            let ids: Vec<usize> = fresh[1..fresh.len() - 1]
                .iter()
                .map(|&p| {
                    at.push(p);
                    at.len() - 1
                })
                .collect();
            v.extend(&ids);
            v.push(w[1]);
            if !ids.is_empty() {
                between.insert((w[0], w[1]), ids);
            }
        }
        e.vertices = v;
        // Each face has its own surface now.
        if let [a, b] = f[..] {
            e.surfaces = (a.min(b), a.max(b));
        }
    }

    let mut faces: Vec<Face> = body.faces().to_vec();
    for (i, f) in faces.iter_mut().enumerate() {
        let old = &body.surfaces()[body.faces()[i].surface];
        let new = &surfaces[i];
        f.surface = i;
        if matches!(new, Surface::Plane { .. }) {
            f.loops = None;
            continue;
        }
        match &mut f.loops {
            Some(loops) => {
                for l in loops {
                    *l = carried(l, &at, new, &between, within);
                }
                let uv = f.loops.iter().flatten().flat_map(|l| &l.uv);
                let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
                for c in uv {
                    for k in 0..2 {
                        lo[k] = lo[k].min(c[k]);
                        hi[k] = hi[k].max(c[k]);
                    }
                }
                f.u_range = (lo[0], hi[0]);
                f.v_range = (lo[1], hi[1]);
            }
            // A band round the surface ends where its rims are now.
            None => {
                let mut ends = (f.u_range, f.v_range);
                for &e in &f.edges {
                    let v = body.edges()[e].vertices[0];
                    let (Some(a), Some(b)) = (old.invert(body.vertices()[v]), new.invert(at[v]))
                    else {
                        continue;
                    };
                    for (range, old, (was, is), wraps) in [
                        (&mut ends.0, f.u_range, (a.0, b.0), f.u_wraps),
                        (&mut ends.1, f.v_range, (a.1, b.1), f.v_wraps),
                    ] {
                        if wraps {
                            continue;
                        }
                        if (old.0 - was).abs() <= (old.1 - was).abs() {
                            range.0 = is;
                        } else {
                            range.1 = is;
                        }
                    }
                }
                (f.u_range, f.v_range) = ends;
            }
        }
    }
    // One on a curved surface, bounded by its edges alone.
    let probe = Body::from_parts(surfaces.clone(), at.clone(), edges.clone(), faces.clone());
    for (i, f) in faces.iter_mut().enumerate() {
        let flat = matches!(surfaces[i], Surface::Plane { .. });
        if flat || (f.loops.is_none() && !f.u_wraps && !f.v_wraps) {
            state_loops(&probe, i, f)?;
        }
    }
    Ok(Body::from_parts(surfaces, at, edges, faces))
}

/// The parameters of a step of a face's outline, from its first end to its
/// second.
pub(super) fn step_uv(f: &Face, step: &[usize]) -> Option<[[f64; 2]; 2]> {
    f.loops.iter().flatten().find_map(|l| {
        let n = l.vertices.len();
        (0..n).find_map(|i| {
            let j = (i + 1) % n;
            match [l.vertices[i], l.vertices[j]] {
                [a, b] if a == step[0] && b == step[1] => Some([l.uv[i], l.uv[j]]),
                [a, b] if a == step[1] && b == step[0] => Some([l.uv[j], l.uv[i]]),
                _ => None,
            }
        })
    })
}

/// All the faces moved `distance` the way they look.
pub(super) fn moved_out(body: &Body, distance: f64, tolerance: f64) -> Result<Body, CadError> {
    let way = |f: &Face| if f.flipped { -distance } else { distance };
    let own = |f: &Face| &body.surfaces()[f.surface];
    let splines = body.faces().iter().map(|f| match own(f) {
        Surface::Nurbs(s) => crate::nurbs::offset(s, way(f), 0.1 * tolerance)
            .map(|s| Some(Surface::nurbs(s)))
            .map_err(|e| CadError(e.to_string())),
        _ => Ok(None),
    });
    let splines = splines.collect::<Result<Vec<_>, _>>()?;
    let free = splines.iter().any(Option::is_some);
    let surface = |f: usize, share: f64| match &splines[f] {
        Some(s) => Some(s.clone()),
        None => {
            let f = &body.faces()[f];
            offset(own(f), way(f) * share)
        }
    };
    let steps = if free { 1 } else { 8 };
    if !free {
        let near = (1e-9 * size_of(body.vertices()), 1e-6);
        return carry(body, &surface, tolerance, steps, near, &HashMap::new());
    }
    // Where its faces run smoothly into each other, or there is only one, a
    // point goes straight out, also at the end of a surface.
    let within = 0.5 * tolerance;
    let mut to: HashMap<usize, Vec<V3>> = HashMap::new();
    for (i, f) in body.faces().iter().enumerate() {
        if let (Some(s), Some(loops)) = (&splines[i], &f.loops) {
            for l in loops {
                for (v, uv) in l.vertices.iter().zip(&l.uv) {
                    to.entry(*v).or_default().push(s.point(uv[0], uv[1]));
                }
            }
            continue;
        }
        let own = own(f);
        let ends = f.edges.iter().flat_map(|&e| &body.edges()[e].vertices);
        for v in ends.copied().collect::<BTreeSet<_>>() {
            let p = body.vertices()[v];
            let n = own.invert(p).and_then(|(u, v)| own.normal(u, v));
            // A tip has none, and is worked out from the others.
            let p = n.map_or([f64::NAN; 3], |n| v3::add(p, v3::scale(n, way(f))));
            to.entry(v).or_default().push(p);
        }
    }
    let known = to.into_iter().filter_map(|(v, all)| {
        let sum = all.iter().fold([0.0; 3], |a, p| v3::add(a, *p));
        let p = v3::scale(sum, 1.0 / all.len() as f64);
        all.iter()
            .all(|q| v3::dist(*q, p) <= within)
            .then_some((v, p))
    });
    let known = known.collect();
    carry(body, &surface, tolerance, steps, (within, 1e-2), &known)
}

/// A loop on the surface that took its own's place: the same vertices, and
/// those added between them.
fn carried(
    l: &TrimLoop,
    at: &[V3],
    surface: &Surface,
    between: &HashMap<(usize, usize), Vec<usize>>,
    within: f64,
) -> TrimLoop {
    let place = |v: usize, near: [f64; 2]| {
        // A spline moved out keeps its parameters, and which side of its seam
        // a point is on with them.
        if matches!(surface, Surface::Nurbs(_))
            && v3::dist(surface.point(near[0], near[1]), at[v]) <= within
        {
            return near;
        }
        if surface.parameter_degenerate_at(at[v]) {
            return [near[0], surface.invert(at[v]).map_or(near[1], |p| p.1)];
        }
        surface
            .invert_near(at[v], (near[0], near[1]))
            .map_or(near, |(u, v)| [u, v])
    };
    let n = l.vertices.len();
    let mut vertices = Vec::with_capacity(n);
    let mut uv: Vec<[f64; 2]> = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (l.vertices[i], l.vertices[(i + 1) % n]);
        let mut near = place(a, l.uv[i]);
        vertices.push(a);
        uv.push(near);
        let ids: Vec<usize> = match (between.get(&(a, b)), between.get(&(b, a))) {
            (Some(ids), _) => ids.clone(),
            (_, Some(ids)) => ids.iter().rev().copied().collect(),
            _ => Vec::new(),
        };
        for v in ids {
            near = place(v, near);
            vertices.push(v);
            uv.push(near);
        }
    }
    let area = (0..uv.len())
        .map(|i| {
            let (a, b) = (uv[i], uv[(i + 1) % uv.len()]);
            a[0] * b[1] - a[1] * b[0]
        })
        .sum::<f64>()
        / 2.0;
    TrimLoop { vertices, uv, area }
}

fn check_solid(body: &Body, tolerance: f64) -> Result<(), CadError> {
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return fail("the tolerance is not a positive number");
    }
    if !body.is_valid_solid(tolerance) {
        return fail("it is not a closed solid");
    }
    Ok(())
}

/// Moves faces out of the solid by a distance each (into it where negative),
/// the faces beside them reaching out or drawing back to meet them.
pub fn move_faces(body: &Body, faces: &[(usize, f64)], tolerance: f64) -> Result<Body, CadError> {
    check_solid(body, tolerance)?;
    let out = moved(body, faces, tolerance)?;
    check_apart(&out, tolerance, "the faces run into the rest of the solid")?;
    Ok(out)
}

fn moved(body: &Body, faces: &[(usize, f64)], tolerance: f64) -> Result<Body, CadError> {
    let mut by = vec![0.0; body.faces().len()];
    for &(f, d) in faces {
        match by.get_mut(f) {
            Some(b) if d.is_finite() => *b = d,
            Some(_) => return fail("a distance is not a number"),
            None => return fail(format!("there is no face {f}")),
        }
    }
    rebuild(
        body,
        &|f, share| {
            let face = &body.faces()[f];
            let d = if face.flipped { -by[f] } else { by[f] };
            offset(&body.surfaces()[face.surface], d * share)
        },
        tolerance,
    )
}

/// Leans faces in by `angle` (radians) as they go up from the `neutral`
/// plane, where they stay as they are: the taper a part needs to leave its
/// mould. Flat faces and round ones upright on the plane can lean.
pub fn draft(
    body: &Body,
    faces: &[usize],
    neutral: &Frame,
    angle: f64,
    tolerance: f64,
) -> Result<Body, CadError> {
    check_solid(body, tolerance)?;
    if angle.is_nan() || angle.abs() >= std::f64::consts::FRAC_PI_2 - 1e-6 {
        return fail("a draft angle is less than a right angle");
    }
    let up = neutral.normal();
    let height = |p: V3| v3::dot(v3::sub(p, neutral.origin), up);
    let lean = |f: usize, share: f64| -> Option<Surface> {
        let face = &body.faces()[f];
        let s = &body.surfaces()[face.surface];
        match *s {
            Surface::Plane {
                origin,
                normal,
                x_dir,
            } => {
                let n = if face.flipped {
                    v3::scale(normal, -1.0)
                } else {
                    normal
                };
                let rise = v3::dot(n, up);
                let level = v3::sub(n, v3::scale(up, rise));
                let flat = v3::normalize(level).filter(|_| rise.abs() < 1.0 - 1e-9)?;
                // Where it stands on the neutral plane.
                let h = height(origin);
                let foot = v3::add(
                    v3::sub(origin, v3::scale(up, h)),
                    v3::scale(flat, h * rise / v3::norm(level)),
                );
                // From the angle it leans at to the one asked for.
                let now = rise.asin() * (1.0 - share) + angle * share;
                let n = v3::add(v3::scale(flat, now.cos()), v3::scale(up, now.sin()));
                let n = if face.flipped { v3::scale(n, -1.0) } else { n };
                Some(Surface::plane(foot, n).with_x_dir(x_dir))
            }
            Surface::Cylinder {
                origin,
                axis,
                x_dir,
                radius,
            } => {
                if v3::norm(v3::cross(axis, up)) > 1e-9 {
                    return None;
                }
                let base = v3::sub(origin, v3::scale(up, height(origin)));
                let way = if face.flipped { 1.0 } else { -1.0 };
                // Over a radius's height, which is as good as any.
                let top = radius + way * (angle * share).tan() * radius * 0.5;
                if top <= 0.0 {
                    return None;
                }
                Some(side_round(base, up, radius, top, radius * 0.5).with_x_dir(x_dir))
            }
            _ => None,
        }
    };
    for &f in faces {
        if f >= body.faces().len() {
            return fail(format!("there is no face {f}"));
        }
        if lean(f, 1.0).is_none() {
            return fail(format!(
                "face {f} cannot be leaned: it must be flat, or round and upright on the plane"
            ));
        }
    }
    let out = rebuild(
        body,
        &|f, share| {
            if faces.contains(&f) {
                lean(f, share)
            } else {
                Some(body.surfaces()[body.faces()[f].surface].clone())
            }
        },
        tolerance,
    )?;
    check_apart(&out, tolerance, "the leaning faces run into the solid")?;
    Ok(out)
}

/// A face of a hollowed solid: the one of the solid's it is, or runs along
/// the other side of the wall from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wall {
    pub face: usize,
    pub inner: bool,
}

/// Hollows a solid out, leaving walls `thickness` thick inside its faces, or
/// outside them where it is negative. The `open` faces are left out; with
/// none, the hollow is closed in.
///
/// The second value says where each face of the result came from.
pub fn shell(
    body: &Body,
    open: &[usize],
    thickness: f64,
    tolerance: f64,
) -> Result<(Body, Vec<Wall>), CadError> {
    check_solid(body, tolerance)?;
    if !thickness.is_finite() || thickness.abs() <= tolerance {
        return fail("a wall needs a thickness");
    }
    let n = body.faces().len();
    if let Some(f) = open.iter().find(|&&f| f >= n) {
        return fail(format!("there is no face {f}"));
    }
    if body.shells().len() != 1 {
        return fail("only a solid in one piece can be hollowed");
    }
    let is_open = |f: usize| open.contains(&f);
    let vertices_of = |f: usize| -> BTreeSet<usize> {
        let edges = body.faces()[f].edges.iter();
        edges
            .flat_map(|&e| body.edges()[e].vertices.iter().copied())
            .collect()
    };
    let flat = |f: usize| {
        matches!(
            body.surfaces()[body.faces()[f].surface],
            Surface::Plane { .. }
        )
    };
    let apart = open.iter().enumerate().all(|(i, &f)| {
        flat(f)
            && open[i + 1..]
                .iter()
                .all(|&g| f == g || vertices_of(f).is_disjoint(&vertices_of(g)))
    });

    if !open.is_empty() && !apart {
        // Openings that run into each other: cut the hollow out through them.
        let t = thickness.abs();
        let wall: Vec<(usize, f64)> = (0..n)
            .map(|f| (f, if is_open(f) { 0.0 } else { t }))
            .collect();
        let whole = if thickness < 0.0 {
            moved(body, &wall, tolerance)?
        } else {
            body.clone()
        };
        let inside: Vec<(usize, f64)> = (0..n)
            .map(|f| {
                let wall = if thickness < 0.0 { 0.0 } else { -t };
                (f, if is_open(f) { t } else { wall })
            })
            .collect();
        let inside = move_faces(body, &inside, tolerance)?;
        let out = whole
            .boolean(&inside, BooleanOp::Difference, tolerance)
            .map_err(|e| CadError(format!("the hollow could not be cut out: {e:?}")))?;
        check_apart(&out, tolerance, "the walls run into each other")?;
        let from = follow(&out, body, thickness, tolerance);
        return Ok((out, from));
    }

    let by: Vec<(usize, f64)> = (0..n)
        .map(|f| (f, if is_open(f) { 0.0 } else { -thickness }))
        .collect();
    let other = moved(body, &by, tolerance)?;
    // The same faces and edges by the same numbers, so that `body` too wants
    // a surface for every face.
    let own = rebuild(
        body,
        &|f, _| Some(body.surfaces()[body.faces()[f].surface].clone()),
        tolerance,
    )?;
    let (outer, inner) = if thickness > 0.0 {
        (own, other)
    } else {
        (other, own)
    };

    let mut surfaces = outer.surfaces().to_vec();
    let mut vertices = outer.vertices().to_vec();
    let mut edges = outer.edges().to_vec();
    let mut faces = outer.faces().to_vec();
    let wall = |face, inner| Wall { face, inner };
    let mut from: Vec<Wall> = (0..n)
        .map(|f| wall(f, thickness < 0.0 && !is_open(f)))
        .collect();
    let (v0, e0) = (vertices.len(), edges.len());
    let mut surface_of = Vec::with_capacity(n);
    for f in 0..n {
        if is_open(f) {
            surface_of.push(f);
        } else {
            surface_of.push(surfaces.len());
            surfaces.push(inner.surfaces()[f].clone());
        }
    }
    vertices.extend(inner.vertices());
    for e in inner.edges() {
        let (a, b) = (surface_of[e.surfaces.0], surface_of[e.surfaces.1]);
        edges.push(Edge {
            surfaces: (a.min(b), a.max(b)),
            vertices: e.vertices.iter().map(|v| v + v0).collect(),
            closed: e.closed,
        });
    }
    for (i, f) in inner.faces().iter().enumerate() {
        let rim = f.edges.iter().map(|e| e + e0);
        if is_open(i) {
            // What is left of an opening is the wall's edge.
            faces[i].edges.extend(rim);
            faces[i].loops = None;
            continue;
        }
        let mut f = f.clone();
        f.edges = rim.collect();
        f.surface = surface_of[i];
        f.flipped = !f.flipped;
        for l in f.loops.iter_mut().flatten() {
            l.vertices.iter_mut().for_each(|v| *v += v0);
        }
        faces.push(f);
        from.push(wall(i, thickness > 0.0));
    }
    let probe = Body::from_parts(
        surfaces.clone(),
        vertices.clone(),
        edges.clone(),
        faces.clone(),
    );
    for &f in open {
        state_loops(&probe, f, &mut faces[f])?;
    }
    let out = Body::from_parts(surfaces, vertices, edges, faces);
    if let Some(d) = out.defects(tolerance).first() {
        return fail(format!("the walls do not close: {d:?}"));
    }
    check_apart(&out, tolerance, "the walls run into each other")?;
    Ok((out, from))
}

fn follow(out: &Body, body: &Body, thickness: f64, tolerance: f64) -> Vec<Wall> {
    out.faces()
        .iter()
        .map(|f| {
            let s = &out.surfaces()[f.surface];
            let off = |g: usize, d: f64| {
                let face = &body.faces()[g];
                let d = if face.flipped { -d } else { d };
                offset(&body.surfaces()[face.surface], d)
                    .is_some_and(|o| same_surface(s, &o, tolerance))
            };
            let find = |d: f64, inner| {
                let face = (0..body.faces().len()).find(|&g| off(g, d))?;
                Some(Wall { face, inner })
            };
            let first = Wall {
                face: 0,
                inner: true,
            };
            find(0.0, false)
                .or_else(|| find(-thickness, true))
                .unwrap_or(first)
        })
        .collect()
}

/// Whether two surfaces are the same set of points, near enough.
pub(super) fn same_surface(a: &Surface, b: &Surface, within: f64) -> bool {
    let near = |p: V3, q: V3| v3::dist(p, q) <= within;
    let along = |p: V3, q: V3| v3::norm(v3::cross(p, q)) <= 1e-7;
    match (a, b) {
        (
            Surface::Plane {
                origin: o,
                normal: n,
                ..
            },
            Surface::Plane {
                origin: q,
                normal: m,
                ..
            },
        ) => along(*n, *m) && v3::dot(v3::sub(*q, *o), *n).abs() <= within,
        (
            Surface::Cylinder {
                origin: o,
                axis: a,
                radius: r,
                ..
            },
            Surface::Cylinder {
                origin: q,
                axis: b,
                radius: s,
                ..
            },
        ) => {
            along(*a, *b)
                && (r - s).abs() <= within
                && v3::norm(v3::cross(v3::sub(*q, *o), *a)) <= within
        }
        (
            Surface::Sphere {
                center: o,
                radius: r,
                ..
            },
            Surface::Sphere {
                center: q,
                radius: s,
                ..
            },
        ) => near(*o, *q) && (r - s).abs() <= within,
        (
            Surface::Cone {
                apex: o,
                axis: a,
                half_angle: h,
                ..
            },
            Surface::Cone {
                apex: q,
                axis: b,
                half_angle: g,
                ..
            },
        ) => near(*o, *q) && along(*a, *b) && v3::dot(*a, *b) > 0.0 && (h - g).abs() <= 1e-7,
        (
            Surface::Torus {
                center: o,
                axis: a,
                major: r,
                minor: m,
                ..
            },
            Surface::Torus {
                center: q,
                axis: b,
                major: s,
                minor: k,
                ..
            },
        ) => near(*o, *q) && along(*a, *b) && (r - s).abs() <= within && (m - k).abs() <= within,
        (Surface::Nurbs(a), Surface::Nurbs(b)) => {
            a.n_u() == b.n_u()
                && a.n_v() == b.n_v()
                && (0..a.n_u()).all(|i| {
                    (0..a.n_v()).all(|j| near(a.control_point(i, j), b.control_point(i, j)))
                })
        }
        _ => false,
    }
}

/// Rounds a straight edge between two flat faces with a radius that runs
/// evenly from `from`, at the edge's first vertex, to `to` at its last.
///
/// A ball that grows as it rolls between two planes sweeps out a cone, so
/// the round is exact. The edge must end in ordinary corners: three flat
/// faces and three straight edges.
pub fn fillet_varying(
    body: &Body,
    edge: usize,
    from: f64,
    to: f64,
    tolerance: f64,
) -> Result<Body, CadError> {
    check_solid(body, tolerance)?;
    if !(from > 0.0 && to > 0.0 && from.is_finite() && to.is_finite()) {
        return fail("both radii must be more than 0");
    }
    let Some(e) = body.edges().get(edge) else {
        return fail(format!("there is no edge {edge}"));
    };
    let ends = [e.vertices[0], *e.vertices.last().unwrap()];
    let at = |v: usize| body.vertices()[v];
    let along = v3::sub(at(ends[1]), at(ends[0]));
    let length = v3::norm(along);
    if e.closed || length <= tolerance {
        return fail("the edge is not a straight line");
    }
    let dir = v3::scale(along, 1.0 / length);
    let size = size_of(body.vertices());
    let straight = |e: &Edge| {
        let (a, b) = (at(e.vertices[0]), at(*e.vertices.last().unwrap()));
        let Some(d) = v3::normalize(v3::sub(b, a)) else {
            return false;
        };
        let off = |v: &usize| v3::norm(v3::cross(v3::sub(at(*v), a), d)) <= 1e-9 * size;
        !e.closed && e.vertices.iter().all(off)
    };
    let faces_of = edge_faces(body);
    let &[fa, fb] = faces_of[edge].as_slice() else {
        return fail("the edge does not join two faces");
    };
    if (from - to).abs() <= 1e-9 * from.max(to) {
        return body
            .fillet(&[edge], from, tolerance)
            .map_err(|e| CadError(format!("{e:?}")));
    }
    if !straight(e) {
        return fail("the edge is not a straight line");
    }
    let plane = |f: usize| -> Result<(V3, V3, bool), CadError> {
        let face = &body.faces()[f];
        match body.surfaces()[face.surface] {
            Surface::Plane { origin, normal, .. } => Ok((origin, normal, face.flipped)),
            _ => fail("the faces along the edge and at its ends must be flat"),
        }
    };
    // Into a face from the edge: to the left of a loop, seen from the side
    // the surface faces.
    let inward = |f: usize| -> Result<V3, CadError> {
        let (_, n, _) = plane(f)?;
        for l in body.face_loops(f) {
            let k = l.vertices.len();
            for i in 0..k {
                let (p, q) = (l.vertices[i], l.vertices[(i + 1) % k]);
                let on = |v: usize| e.vertices.contains(&v);
                if p != q && on(p) && on(q) {
                    let way = v3::dot(v3::sub(at(q), at(p)), dir).signum();
                    return Ok(v3::scale(v3::cross(n, dir), way));
                }
            }
        }
        fail("the edge is not on its face's outline")
    };
    let (ia, ib) = (inward(fa)?, inward(fb)?);
    let (_, nb, back) = plane(fb)?;
    let convex = v3::dot(ia, nb) * if back { -1.0 } else { 1.0 } < 0.0;
    let half = v3::dot(ia, ib).clamp(-1.0, 1.0).acos() / 2.0;
    if half < 1e-4 || half > std::f64::consts::FRAC_PI_2 - 1e-4 {
        return fail("the faces along the edge are too nearly parallel");
    }

    // The cone, from its tip on the edge's line towards the thicker end.
    let grow = (to - from) / length;
    let (tip, way, k) = {
        let tip = v3::sub(at(ends[0]), v3::scale(dir, from / grow));
        (tip, v3::scale(dir, grow.signum()), grow.abs())
    };
    let middle = v3::normalize(v3::add(ia, ib)).unwrap_or(ia);
    let spine = v3::add(way, v3::scale(middle, k / half.sin()));
    let l = v3::norm(spine);
    let cone = Surface::cone(tip, spine, (k / l).asin()).with_x_dir(v3::scale(middle, -1.0));
    let touch = |i: V3| v3::add(way, v3::scale(i, k / half.tan()));
    let (ga, gb) = (touch(ia), touch(ib));

    let mut vertices = body.vertices().to_vec();
    let mut edges = body.edges().to_vec();
    let mut faces = body.faces().to_vec();
    let mut surfaces = body.surfaces().to_vec();
    let round = surfaces.len();
    surfaces.push(cone.clone());
    let mut arcs = Vec::new();
    let mut sides = [Vec::new(), Vec::new()];
    for &v in &ends {
        let here: Vec<usize> = (0..edges.len())
            .filter(|&e| body.edges()[e].vertices.contains(&v))
            .collect();
        let across: BTreeSet<usize> = here
            .iter()
            .flat_map(|&e| faces_of[e].iter().copied())
            .filter(|&f| f != fa && f != fb)
            .collect();
        let bad = "the edge must end in corners of three flat faces and three straight edges";
        let (true, Some(&fc)) = (here.len() == 3 && across.len() == 1, across.first()) else {
            return fail(bad);
        };
        let (o, n, _) = plane(fc)?;
        // A straight line of the cone's, to where the end face cuts it.
        let cut = |g: V3| -> Result<V3, CadError> {
            let t = v3::dot(v3::sub(o, tip), n) / v3::dot(g, n);
            if !(t.is_finite() && t > 0.0) {
                return fail("the round does not reach the face at the edge's end");
            }
            Ok(v3::add(tip, v3::scale(g, t)))
        };
        let (pa, pb) = (cut(ga)?, cut(gb)?);
        for (f, p, which) in [(fa, pa, 0), (fb, pb, 1)] {
            let Some(&beside) = here
                .iter()
                .find(|&&e| e != edge && faces_of[e].contains(&f) && faces_of[e].contains(&fc))
            else {
                return fail(bad);
            };
            let b = &body.edges()[beside];
            if !straight(b) {
                return fail(bad);
            }
            let first = b.vertices[0] == v;
            let other = if first {
                *b.vertices.last().unwrap()
            } else {
                b.vertices[0]
            };
            let run = v3::sub(at(other), at(v));
            let gone = v3::dot(v3::sub(p, at(v)), run) / v3::dot(run, run);
            if gone <= 0.0 || gone >= 1.0 - tolerance / v3::norm(run) {
                return fail("the round is wider than the faces beside the edge");
            }
            vertices.push(p);
            let id = vertices.len() - 1;
            edges[beside].vertices = if first {
                vec![id, other]
            } else {
                vec![other, id]
            };
            sides[which].push(id);
        }
        // The arc between, on the cone and on the end face.
        let (Some((ua, _)), Some((ub, _))) = (cone.invert(pa), cone.invert(pb)) else {
            return fail("the round has no end");
        };
        let point = |t: f64| -> Result<V3, CadError> {
            cut(v3::sub(cone.point(ua + (ub - ua) * t, 1.0), tip))
        };
        let mut arc = vec![*sides[0].last().unwrap()];
        for p in super::build::curve_points(&point, tolerance)? {
            vertices.push(p);
            arc.push(vertices.len() - 1);
        }
        arc.push(*sides[1].last().unwrap());
        arcs.push((fc, arc));
    }
    let mut fresh = |f: usize, v: Vec<usize>, slot: Option<usize>| {
        let s = faces[f].surface;
        let e = Edge {
            surfaces: (s.min(round), s.max(round)),
            vertices: v,
            closed: false,
        };
        let i = match slot {
            Some(i) => {
                edges[i] = e;
                i
            }
            None => {
                edges.push(e);
                edges.len() - 1
            }
        };
        if !faces[f].edges.contains(&i) {
            faces[f].edges.push(i);
        }
        i
    };
    let [a, b] = sides;
    let mut bounds = vec![fresh(fa, a, Some(edge)), fresh(fb, b, None)];
    for (f, arc) in arcs {
        bounds.push(fresh(f, arc, None));
    }
    faces[fb].edges.retain(|&e| e != edge);
    faces.push(Face {
        surface: round,
        edges: bounds,
        flipped: !convex,
        u_range: (0.0, 0.0),
        v_range: (0.0, 0.0),
        u_wraps: false,
        v_wraps: false,
        loops: None,
    });
    for f in faces.iter_mut() {
        if matches!(surfaces[f.surface], Surface::Plane { .. }) {
            f.loops = None;
        }
    }
    let probe = Body::from_parts(
        surfaces.clone(),
        vertices.clone(),
        edges.clone(),
        faces.clone(),
    );
    let last = faces.len() - 1;
    for i in [fa, fb, last] {
        state_loops(&probe, i, &mut faces[i])?;
    }
    let out = Body::from_parts(surfaces, vertices, edges, faces);
    if let Some(d) = out.defects(tolerance).first() {
        return fail(format!("the round does not close: {d:?}"));
    }
    check_apart(&out, tolerance, "the round runs into the rest of the solid")?;
    Ok(out)
}
