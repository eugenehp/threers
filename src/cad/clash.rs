//! Parts that are in each other's way.

use super::project::Shown;
use super::repeat::Rigid;
use super::snap::triangles;
use super::thread::Threaded;
use crate::brep::{Body, BooleanOp};
use crate::core::{BufferAttribute, BufferGeometry};
use crate::exact_csg::{boolean, BooleanOutcome, Op};
use crate::geometries::quad_remesh::Tree;
use crate::math::Matrix4;
use crate::nurbs::{v3, V3};

/// Two parts in one place.
#[derive(Debug, Clone)]
pub struct Clash {
    /// Which, by their numbers in what was given.
    pub parts: [usize; 2],
    /// How deep one is in the other, about.
    pub depth: f64,
    /// Of what they share.
    pub volume: f64,
    /// Where it is deepest.
    pub at: V3,
    /// What they share, to show it.
    pub overlap: BufferGeometry,
}

/// What [`clashes`] found.
#[derive(Debug, Clone, Default)]
pub struct Clashes {
    /// The deepest first.
    pub found: Vec<Clash>,
    /// Pairs it could not tell about.
    pub unsure: Vec<[usize; 2]>,
}

impl Clashes {
    /// None found, and none left open.
    pub fn is_clear(&self) -> bool {
        self.found.is_empty() && self.unsure.is_empty()
    }
}

type Tri = [V3; 3];

struct Placed {
    body: Body,
    tris: Vec<Tri>,
    lo: V3,
    hi: V3,
    threads: Vec<Threaded>,
}

/// Finds the parts that are in one another by more than `tolerance`.
///
/// Parts that touch do not clash, nor does a pin in a hole of its own size: an
/// overlap no deeper than `tolerance` is contact. Round faces are divided finer
/// than that. A screw does not clash with a hole threaded for it, whether the
/// threads are marked or cut.
///
/// ```
/// use threers::brep::Body;
/// use threers::cad::{clashes, Combine, Feature, History, Pose, Shown};
/// use threers::Params;
///
/// let mut cube = History::new(1e-3);
/// let body = Box::new(Body::cuboid([2.0, 2.0, 2.0]));
/// cube.add("cube", Feature::Solid { body, combine: Combine::Add });
/// let cube = cube.rebuild(&Params::new())?;
///
/// let at = |x: f64| Shown { part: cube, pose: Pose::at([x, 0.0, 0.0]) };
/// // The first two touch; the last is half a unit into the second.
/// let all = clashes(&[at(0.0), at(2.0), at(3.5)], 1e-3);
/// assert_eq!(all.found.len(), 1);
/// assert_eq!(all.found[0].parts, [1, 2]);
/// assert!((all.found[0].volume - 2.0).abs() < 1e-4);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn clashes(shown: &[Shown], tolerance: f64) -> Clashes {
    let mut out = Clashes::default();
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        out.unsure = pairs(shown.len()).collect();
        return out;
    }
    let placed: Vec<Option<Placed>> = shown.iter().map(|s| place(s, tolerance)).collect();
    for [i, j] in pairs(shown.len()) {
        let (Some(a), Some(b)) = (&placed[i], &placed[j]) else {
            out.unsure.push([i, j]);
            continue;
        };
        if (0..3).any(|k| a.hi[k].min(b.hi[k]) - a.lo[k].max(b.lo[k]) <= tolerance) {
            continue;
        }
        match overlap(a, b, tolerance) {
            Some(Some(c)) => out.found.push(Clash { parts: [i, j], ..c }),
            Some(None) => {}
            None => out.unsure.push([i, j]),
        }
    }
    out.found.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    out
}

fn pairs(n: usize) -> impl Iterator<Item = [usize; 2]> {
    (0..n).flat_map(move |i| (i + 1..n).map(move |j| [i, j]))
}

fn place(s: &Shown, tolerance: f64) -> Option<Placed> {
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a| s.pose.vector(a));
    let body = Rigid::to(axes, s.pose.origin).body(&s.part.body).ok()?;
    let tris = meshed(&body, 0.25 * tolerance);
    let (lo, hi) = extent(&tris);
    let threads = s.part.threads.iter().map(|t| Threaded {
        from: s.pose.point(t.from),
        to: s.pose.point(t.to),
        ..t.clone()
    });
    Some(Placed {
        threads: threads.collect(),
        body,
        tris,
        lo,
        hi,
    })
}

fn meshed(body: &Body, tolerance: f64) -> Vec<Tri> {
    let mut body = body.clone();
    body.refine_edges(tolerance);
    let (mesh, _) = body.tessellate(tolerance);
    let tris = triangles(&mesh, &Matrix4::identity());
    tris.iter().map(|(t, _)| *t).collect()
}

fn extent(tris: &[Tri]) -> (V3, V3) {
    let mut b = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in tris.iter().flatten() {
        for k in 0..3 {
            b.0[k] = b.0[k].min(p[k]);
            b.1[k] = b.1[k].max(p[k]);
        }
    }
    b
}

fn geometry(tris: &[Tri], about: V3) -> BufferGeometry {
    let points = tris.iter().flatten().map(|p| v3::sub(*p, about));
    let mut g = BufferGeometry::new();
    let p = points.flatten().map(|c| c as f32).collect();
    g.set_attribute("position", BufferAttribute::new(p, 3));
    g
}

/// The solid two share, as triangles; `None` if that cannot be told.
fn shared(a: &Body, b: &Body, about: V3, tolerance: f64) -> Option<Vec<Tri>> {
    if let Ok(body) = a.boolean(b, BooleanOp::Intersection, 0.1 * tolerance) {
        return Some(match body.faces().is_empty() {
            true => Vec::new(),
            false => meshed(&body, 0.25 * tolerance),
        });
    }
    // Faces that nearly lie on each other can defeat both ways. A push of a
    // hundredth of what counts as contact parts them.
    let (ta, tb) = (meshed(a, tolerance), meshed(b, tolerance));
    let nudge = 0.01 * tolerance;
    let ways = [[0.0; 3], [nudge, 0.6 * nudge, 0.3 * nudge]];
    ways.into_iter().find_map(|by| {
        let (ga, gb) = (geometry(&ta, about), geometry(&tb, v3::sub(about, by)));
        let BooleanOutcome::Exact(g) = boolean(&ga, &gb, Op::Intersection) else {
            return None;
        };
        let all = triangles(&g, &Matrix4::identity());
        Some(
            all.iter()
                .map(|(t, _)| t.map(|p| v3::add(p, about)))
                .collect(),
        )
    })
}

/// The clash of two, `Some(None)` if there is none, and `None` if that cannot
/// be told.
fn overlap(a: &Placed, b: &Placed, tolerance: f64) -> Option<Option<Clash>> {
    // Near the middle of the two, for the sake of ones far from the origin.
    let about = v3::scale(v3::add(a.lo, a.hi), 0.5);
    let mut bodies = [a.body.clone(), b.body.clone()];
    for s in &a.threads {
        for t in b.threads.iter().filter(|t| fits(s, t, tolerance)) {
            // Where the two are screwed together, the hole counts as wide as
            // the screw.
            if let Some(bore) = bore(s, t, tolerance) {
                let hole = &mut bodies[usize::from(t.inside)];
                *hole = hole
                    .boolean(&bore, BooleanOp::Difference, 0.1 * tolerance)
                    .ok()?;
            }
        }
    }
    let tris = shared(&bodies[0], &bodies[1], about, tolerance)?;
    if tris.is_empty() {
        return Some(None);
    }
    let volume = tris.iter().map(|t| {
        let [p, q, r] = t.map(|p| v3::sub(p, about));
        v3::dot(p, v3::cross(q, r)) / 6.0
    });
    let volume: f64 = volume.sum();
    let (lo, hi) = extent(&tris);
    let size = v3::dist(lo, hi);
    let near = |p: &Placed| {
        // Only what is by the overlap can be nearest to a point of it, or else
        // it is further than that is large.
        let by = |t: &&Tri| {
            let (l, h) = extent(std::slice::from_ref(*t));
            (0..3).all(|k| l[k] <= hi[k] + size && h[k] >= lo[k] - size)
        };
        Tree::new(p.tris.iter().filter(by).copied().collect())
    };
    let trees = [near(a), near(b)];
    let mut deepest = (0.0, lo);
    for t in &tris {
        for p in samples(t, 0.1 * size) {
            let far = trees.iter().map(|t| match t.nearest(p) {
                Some(q) => v3::dist(p, q),
                None => size,
            });
            let depth = far.fold(0.0, f64::max);
            if depth > deepest.0 {
                deepest = (depth, p);
            }
        }
    }
    // Solids that share all of their faces have no point of one deep in the
    // other: there it is how thick the overlap is.
    let (thick, middle) = thickness(&tris);
    if thick > 1.001 * deepest.0 {
        deepest = (thick, middle);
    }
    if deepest.0 <= tolerance {
        return Some(None);
    }
    Some(Some(Clash {
        parts: [0, 0],
        depth: deepest.0,
        volume,
        at: deepest.1,
        overlap: geometry(&tris, [0.0; 3]),
    }))
}

/// Points over a triangle, about `step` apart.
fn samples(t: &Tri, step: f64) -> Vec<V3> {
    let [a, b, c] = *t;
    let long = v3::dist(a, b).max(v3::dist(b, c)).max(v3::dist(c, a));
    let n = ((long / step).ceil() as usize).clamp(1, 24);
    let mut out = vec![v3::scale(v3::add(a, v3::add(b, c)), 1.0 / 3.0)];
    for i in 0..=n {
        for j in 0..=n - i {
            let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
            let on = v3::add(v3::scale(v3::sub(b, a), u), v3::scale(v3::sub(c, a), v));
            out.push(v3::add(a, on));
        }
    }
    out
}

/// How thick a solid is at its thickest, about, and where: twice the distance
/// to its surface from halfway through it.
fn thickness(tris: &[Tri]) -> (f64, V3) {
    let square = |t: &Tri| v3::cross(v3::sub(t[1], t[0]), v3::sub(t[2], t[0]));
    let mut large: Vec<(f64, usize)> = Vec::new();
    large.extend(tris.iter().map(|t| v3::norm(square(t))).zip(0..));
    large.sort_by(|a, b| b.0.total_cmp(&a.0));
    let tree = Tree::new(tris.to_vec());
    let mut best = (0.0, [0.0; 3]);
    for &(_, i) in large.iter().take(48) {
        let t = &tris[i];
        let Some(n) = v3::normalize(square(t)) else {
            continue;
        };
        let from = v3::scale(v3::add(t[0], v3::add(t[1], t[2])), 1.0 / 3.0);
        let through = (0..tris.len()).filter(|&k| k != i).filter_map(|k| {
            // Where the way in meets this one.
            let [a, b, c] = tris[k];
            let m = square(&tris[k]);
            let down = -v3::dot(m, n);
            if down.abs() <= 1e-12 * v3::norm(m) {
                return None;
            }
            let far = v3::dot(m, v3::sub(a, from)) / down;
            let p = v3::sub(from, v3::scale(n, far));
            let within = [(a, b), (b, c), (c, a)]
                .iter()
                .all(|(a, b)| v3::dot(v3::cross(v3::sub(*b, *a), v3::sub(p, *a)), m) >= 0.0);
            (far > 0.0 && within).then_some(far)
        });
        let far = through.fold(f64::MAX, f64::min);
        if far == f64::MAX {
            continue;
        }
        let middle = v3::sub(from, v3::scale(n, 0.5 * far));
        let near = tree.nearest(middle).map_or(0.0, |q| v3::dist(q, middle));
        if 2.0 * near > best.0 {
            best = (2.0 * near, middle);
        }
    }
    best
}

/// A screw in the hole threaded for it.
fn fits(a: &Threaded, b: &Threaded, tolerance: f64) -> bool {
    let same = |p: f64, q: f64| (p - q).abs() <= 1e-6 * a.diameter;
    let (Some(x), Some(y)) = (
        v3::normalize(v3::sub(a.to, a.from)),
        v3::normalize(v3::sub(b.to, b.from)),
    ) else {
        return false;
    };
    let off = v3::sub(b.from, a.from);
    let aside = v3::norm(v3::sub(off, v3::scale(x, v3::dot(off, x))));
    a.inside != b.inside
        && a.left == b.left
        && same(a.diameter, b.diameter)
        && same(a.pitch, b.pitch)
        && v3::norm(v3::cross(x, y)) < 1e-6
        && aside <= tolerance
}

/// What is as wide as the screw along the length two threads share.
fn bore(a: &Threaded, b: &Threaded, tolerance: f64) -> Option<Body> {
    let (screw, hole) = if a.inside { (b, a) } else { (a, b) };
    let axis = v3::normalize(v3::sub(hole.to, hole.from))?;
    let at = |p: V3| v3::dot(v3::sub(p, hole.from), axis);
    let (p, q) = (at(screw.from), at(screw.to));
    let (mut lo, mut hi) = (p.min(q).max(0.0), p.max(q).min(hole.length()));
    if hi - lo <= tolerance {
        return None;
    }
    // A cut groove is half a pitch wide beyond where its middle ends.
    if hole.modelled && !hole.whole && hi >= hole.length() {
        hi += 0.6 * hole.pitch;
    }
    if screw.modelled && lo > 0.0 {
        lo = (lo - 0.6 * hole.pitch).max(0.0);
    }
    let from = v3::add(hole.from, v3::scale(axis, lo));
    let wide = 0.5 * hole.diameter + tolerance;
    Some(Body::cylinder(from, axis, wide, hi - lo))
}
