//! Bounding spheres and normal cones.
//!
//! Three different things are called "bounds" in a meshlet hierarchy and they
//! must not be confused:
//!
//! * the **culling sphere**, the smallest sphere around a meshlet's own
//!   vertices, tested against the view frustum;
//! * the **normal cone**, which lets a meshlet be dropped when every one of
//!   its triangles faces away from the eye;
//! * the **LOD sphere**, which is not tight at all. It belongs to a group,
//!   encloses the LOD spheres of everything that group was simplified from,
//!   and exists so that a parent's projected error can never be smaller than
//!   a child's (see [`enclose_spheres`]).

use crate::v3::{add, cross, dist, dot, len, len_sq, normalize, round_up, scale, sub, P3};

/// A candidate sphere in Welzl's algorithm. `r2 < 0` is the empty sphere.
#[derive(Clone, Copy)]
struct Ball {
    c: P3,
    r2: f64,
}

impl Ball {
    /// Whether `p` is inside, with one part in 10⁹ of slack on the squared
    /// radius: points that define the sphere must count as inside it, or the
    /// algorithm pushes the same point onto its support for ever.
    fn contains(&self, p: P3) -> bool {
        self.r2 >= 0.0 && len_sq(sub(p, self.c)) <= self.r2 * (1.0 + 1e-9) + 1e-300
    }
}

/// The sphere through two points with them as a diameter.
fn ball2(a: P3, b: P3) -> Ball {
    let c = scale(add(a, b), 0.5);
    Ball {
        c,
        r2: len_sq(sub(a, c)),
    }
}

/// The smallest sphere with three points on its surface: its centre is the
/// circumcentre of the triangle, in the triangle's plane. `None` when the
/// points are collinear.
fn ball3(a: P3, b: P3, c: P3) -> Option<Ball> {
    let u = sub(b, a);
    let v = sub(c, a);
    let w = cross(u, v);
    let w2 = len_sq(w);
    if w2 <= 1e-24 * len_sq(u) * len_sq(v) {
        return None;
    }
    let off = scale(
        add(scale(cross(v, w), len_sq(u)), scale(cross(w, u), len_sq(v))),
        1.0 / (2.0 * w2),
    );
    Some(Ball {
        c: add(a, off),
        r2: len_sq(off),
    })
}

/// The sphere through four points: the centre `x` (relative to `a`) solves
/// `2(p − a)·x = |p − a|²` for the other three, by Cramer's rule. `None` when
/// the four are coplanar.
fn ball4(a: P3, b: P3, c: P3, d: P3) -> Option<Ball> {
    let r = [sub(b, a), sub(c, a), sub(d, a)];
    let det = dot(r[0], cross(r[1], r[2]));
    let size = len(r[0]) * len(r[1]) * len(r[2]);
    if det.abs() <= 1e-12 * size {
        return None;
    }
    let k = [len_sq(r[0]), len_sq(r[1]), len_sq(r[2])];
    let off = scale(
        add(
            add(
                scale(cross(r[1], r[2]), k[0]),
                scale(cross(r[2], r[0]), k[1]),
            ),
            scale(cross(r[0], r[1]), k[2]),
        ),
        1.0 / (2.0 * det),
    );
    Some(Ball {
        c: add(a, off),
        r2: len_sq(off),
    })
}

/// The smallest sphere with all of `s` (at most four points) on its surface.
/// Degenerate supports fall back to the sphere of fewer points; the caller
/// re-measures the radius at the end, so a fallback costs tightness, never
/// containment.
fn ball_of(s: &[P3]) -> Ball {
    match s.len() {
        0 => Ball {
            c: [0.0; 3],
            r2: -1.0,
        },
        1 => Ball { c: s[0], r2: 0.0 },
        2 => ball2(s[0], s[1]),
        3 => ball3(s[0], s[1], s[2]).unwrap_or_else(|| {
            // Collinear: the two that are furthest apart span the other.
            let pairs = [(0, 1), (0, 2), (1, 2)];
            let mut best = pairs[0];
            for p in pairs {
                if len_sq(sub(s[p.0], s[p.1])) > len_sq(sub(s[best.0], s[best.1])) {
                    best = p;
                }
            }
            ball2(s[best.0], s[best.1])
        }),
        _ => ball4(s[0], s[1], s[2], s[3]).unwrap_or_else(|| ball_of(&s[..3])),
    }
}

/// Welzl's algorithm with move-to-front: the smallest sphere around the
/// first `n` points that has every point of `support` on its surface. A point
/// found outside the current sphere must lie on the surface of the answer, so
/// it joins the support and the points before it are solved again; moving it
/// to the front makes the next pass find the important points first. The
/// recursion is at most four deep because four points fix a sphere.
fn welzl(points: &mut [P3], n: usize, support: &mut Vec<P3>) -> Ball {
    let mut ball = ball_of(support);
    if support.len() == 4 {
        return ball;
    }
    for i in 0..n {
        if !ball.contains(points[i]) {
            support.push(points[i]);
            ball = welzl(points, i, support);
            support.pop();
            points[..=i].rotate_right(1);
        }
    }
    ball
}

/// The smallest sphere that contains every point: centre and radius. The
/// radius is measured from the centre afterwards, so the sphere contains the
/// points whatever rounding did on the way. No points give radius zero at
/// the origin.
pub(crate) fn min_sphere(points: &[P3]) -> (P3, f64) {
    if points.is_empty() {
        return ([0.0; 3], 0.0);
    }
    let mut work = points.to_vec();
    let n = work.len();
    let ball = welzl(&mut work, n, &mut Vec::with_capacity(4));
    let c = if ball.r2 >= 0.0 && ball.c.iter().all(|v| v.is_finite()) {
        ball.c
    } else {
        points[0]
    };
    let r = points.iter().map(|p| dist(*p, c)).fold(0.0, f64::max);
    (c, r)
}

/// A sphere around a set of spheres, as `f32`, that contains each of them
/// when the containment is checked in `f64` on the stored numbers.
///
/// This is what makes the hierarchy's error monotonic for every eye
/// position, not just on average: an eye is never further from the surface
/// of a sphere than from the surface of a sphere inside it. So the centre is
/// rounded to `f32` first, the radius is then measured from that rounded
/// centre as the largest `|c − cᵢ| + rᵢ`, padded by a millionth for the
/// rounding of the measurement itself, and rounded up.
pub(crate) fn enclose_spheres(spheres: &[([f32; 3], f32)]) -> ([f32; 3], f32) {
    let as64 = |s: &([f32; 3], f32)| ([s.0[0] as f64, s.0[1] as f64, s.0[2] as f64], s.1 as f64);
    let Some(first) = spheres.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return ([0.0; 3], 0.0);
    };
    // Start from the largest and grow just enough to take in each other one:
    // the smallest sphere around two spheres has its centre on the line
    // between their centres.
    let (mut c, mut r) = as64(first);
    for s in spheres {
        let (sc, sr) = as64(s);
        let d = dist(c, sc);
        if d + sr > r {
            if d + r <= sr {
                c = sc;
                r = sr;
            } else {
                let nr = (d + r + sr) * 0.5;
                if d > 0.0 {
                    c = add(c, scale(sub(sc, c), (nr - r) / d));
                }
                r = nr;
            }
        }
    }
    let cf = [c[0] as f32, c[1] as f32, c[2] as f32];
    let c = [cf[0] as f64, cf[1] as f64, cf[2] as f64];
    let need = spheres
        .iter()
        .map(|s| {
            let (sc, sr) = as64(s);
            dist(c, sc) + sr
        })
        .fold(0.0, f64::max);
    (cf, round_up(need * (1.0 + 1e-6)))
}

/// A cone that contains every triangle normal of a meshlet, with an apex
/// placed so that one dot product decides whether the whole meshlet faces
/// away from an eye.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cone {
    pub axis: P3,
    /// The sine of the cone's half-angle; 1 with a zero axis when the normals
    /// spread over a hemisphere or more and the cone can cull nothing.
    pub cutoff: f64,
    pub apex: P3,
}

/// The normal cone of a set of triangles around `centre`.
///
/// The axis is the direction of the centre of the smallest sphere around the
/// unit normals, which is the axis of the narrowest cone that holds them.
/// With `m` the smallest `axis·nᵢ`, a direction `d` with `d·axis ≥ √(1 − m²)`
/// is within 90° of every normal. The apex is slid back along the axis until
/// it is behind the plane of every triangle; then for an eye `e` with
/// `(apex − e)` in that set of directions, `(x − e)·nᵢ = (x − apex)·nᵢ +
/// (apex − e)·nᵢ ≥ 0` for every point `x` of every triangle `i`: all of them
/// face away.
pub(crate) fn normal_cone(tris: &[[P3; 3]], centre: P3, radius: f64) -> Cone {
    let none = Cone {
        axis: [0.0; 3],
        cutoff: 1.0,
        apex: centre,
    };
    let mut normals = Vec::with_capacity(tris.len());
    let mut corners = Vec::with_capacity(tris.len());
    for t in tris {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let l = len(n);
        // A triangle with no area has no facing and constrains nothing.
        if l > 1e-30 {
            normals.push(scale(n, 1.0 / l));
            corners.push(t[0]);
        }
    }
    if normals.is_empty() {
        return none;
    }
    let (c, _) = min_sphere(&normals);
    if len(c) < 1e-6 {
        return none;
    }
    let axis = normalize(c);
    let min_dot = normals.iter().map(|n| dot(*n, axis)).fold(1.0, f64::min);
    // Below about 84° of half-angle the cone is so wide that it would cull
    // from almost nowhere, and the apex runs off towards infinity.
    if min_dot <= 0.1 {
        return none;
    }
    let mut back = 0.0f64;
    for (n, p) in normals.iter().zip(&corners) {
        back = back.max(dot(sub(centre, *p), *n) / dot(axis, *n));
    }
    // Both pads are there so the stored f32 values err on the side of
    // drawing: the apex a little further back, the cone a little wider.
    back += 1e-5 * (radius + len(centre));
    let cutoff = ((1.0 - min_dot * min_dot).max(0.0).sqrt() + 1e-5).min(1.0);
    Cone {
        axis,
        cutoff,
        apex: sub(centre, scale(axis, back)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    /// The smallest enclosing sphere is fixed by two, three or four of the
    /// points. So try every such subset, keep the smallest sphere that holds
    /// all the points, and that is the answer by exhaustion.
    fn brute_force(points: &[P3]) -> f64 {
        let n = points.len();
        let holds = |b: &Ball| {
            points
                .iter()
                .all(|p| len_sq(sub(*p, b.c)) <= b.r2 * (1.0 + 1e-9) + 1e-12)
        };
        let mut best = f64::INFINITY;
        let mut consider = |b: Ball| {
            if holds(&b) {
                best = best.min(b.r2.sqrt());
            }
        };
        for i in 0..n {
            for j in i + 1..n {
                consider(ball2(points[i], points[j]));
                for k in j + 1..n {
                    if let Some(b) = ball3(points[i], points[j], points[k]) {
                        consider(b);
                    }
                    for l in k + 1..n {
                        if let Some(b) = ball4(points[i], points[j], points[k], points[l]) {
                            consider(b);
                        }
                    }
                }
            }
        }
        best
    }

    #[test]
    fn min_sphere_matches_exhaustive_search() {
        let mut rng = Rng::new(7);
        for round in 0..200 {
            let n = 2 + rng.below(11);
            let flat = round % 5 == 0;
            let points: Vec<P3> = (0..n)
                .map(|_| {
                    let p = rng.in_sphere();
                    [
                        p.x as f64,
                        p.y as f64 * 3.0,
                        if flat { 0.0 } else { p.z as f64 },
                    ]
                })
                .collect();
            let (c, r) = min_sphere(&points);
            for p in &points {
                assert!(
                    dist(*p, c) <= r + 1e-12,
                    "point outside its bounding sphere"
                );
            }
            let truth = brute_force(&points);
            assert!(
                (r - truth).abs() <= 1e-6 * truth.max(1e-9),
                "round {round}: {r} vs {truth}"
            );
        }
    }

    #[test]
    fn min_sphere_survives_degenerate_sets() {
        assert_eq!(min_sphere(&[]).1, 0.0);
        assert_eq!(min_sphere(&[[1.0, 2.0, 3.0]]), ([1.0, 2.0, 3.0], 0.0));
        // Many copies of one point, a line, and a square grid whose corners
        // are all on one circle.
        let same = vec![[0.5, 0.5, 0.5]; 9];
        assert!(min_sphere(&same).1 < 1e-12);
        let line: Vec<P3> = (0..10).map(|i| [i as f64, 2.0 * i as f64, 0.0]).collect();
        let (_, r) = min_sphere(&line);
        assert!((r - 0.5 * dist(line[0], line[9])).abs() < 1e-9);
        let grid: Vec<P3> = (0..25)
            .map(|i| [(i % 5) as f64, (i / 5) as f64, 0.0])
            .collect();
        let (c, r) = min_sphere(&grid);
        assert!(dist(c, [2.0, 2.0, 0.0]) < 1e-6 && (r - 8f64.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn enclosing_sphere_contains_every_member() {
        let mut rng = Rng::new(11);
        for _ in 0..500 {
            let n = 1 + rng.below(6);
            let spheres: Vec<([f32; 3], f32)> = (0..n)
                .map(|_| {
                    let c = rng.in_sphere() * 100.0;
                    ([c.x, c.y, c.z], rng.range(0.0, 30.0))
                })
                .collect();
            let (c, r) = enclose_spheres(&spheres);
            let c = [c[0] as f64, c[1] as f64, c[2] as f64];
            for (sc, sr) in &spheres {
                let sc = [sc[0] as f64, sc[1] as f64, sc[2] as f64];
                assert!(dist(c, sc) + *sr as f64 <= r as f64);
            }
            // And it is not absurdly loose: never more than the sphere
            // through the two furthest-apart surfaces would need, doubled.
            let mut span = 0.0f64;
            for a in &spheres {
                for b in &spheres {
                    let d = dist(
                        [a.0[0] as f64, a.0[1] as f64, a.0[2] as f64],
                        [b.0[0] as f64, b.0[1] as f64, b.0[2] as f64],
                    );
                    span = span.max(d + a.1 as f64 + b.1 as f64);
                }
            }
            assert!(r as f64 <= span * 1.0001 + 1e-6);
        }
    }

    #[test]
    fn cone_of_a_flat_patch_is_its_normal() {
        let tris = [
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        ];
        let cone = normal_cone(&tris, [0.5, 0.5, 0.0], 0.8);
        assert!(dist(cone.axis, [0.0, 0.0, 1.0]) < 1e-9);
        assert!(cone.cutoff < 1e-3);
        // A closed box's normals point every way: no cone.
        let both = [tris[0], [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]];
        let cone = normal_cone(&both, [0.5, 0.5, 0.0], 0.8);
        assert_eq!(cone.cutoff, 1.0);
        assert_eq!(cone.axis, [0.0; 3]);
    }
}
