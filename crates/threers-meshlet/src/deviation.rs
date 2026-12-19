//! How far a simplified surface is from the source.
//!
//! The error a group records is not the simplifier's own estimate. A quadric
//! measures distance to planes, summed and squared, and says nothing
//! trustworthy about how far the new surface actually sits from the old one.
//! Nor is it the sum of the errors of each level's step, which is a true
//! bound but, seven levels up, several times too large — and an error that
//! is four times too large means drawing a level of detail four times closer
//! than needed. So after a group has been simplified, its new surface is
//! measured against the *source* mesh directly, both ways — a sampled,
//! two-sided Hausdorff distance, in world units:
//!
//! * **New surface to source.** On each new triangle, the points of a
//!   barycentric lattice (a chord over a curved surface is furthest from it
//!   near the middle) are each taken to the nearest point of the source.
//! * **Source to new surface.** Every source vertex (a peak or a pit that
//!   the new surface may now cut across) of the part of the source this
//!   group stands for is taken to the nearest point of the group's new
//!   surface; and so are the centroid of every source triangle and the
//!   midpoint of every source edge, for as long as the error is small
//!   enough beside the triangle for a point between its vertices to matter
//!   (see [`BETWEEN_VERTICES`]). Which part of the source a group stands
//!   for is tracked by handing each such sample point on, at every level,
//!   to the new meshlet it turned out to be nearest to.
//!
//! It is a sample and not a proof: the true maximum can sit between sample
//! points and be a little larger. [`SAFETY`] is the margin for that.

use crate::v3::{add, cross, dot, len_sq, scale, sub, P3};

/// Divisions of each new triangle's sides in the sample lattice. Four puts
/// samples at the edge midpoints and quarter points and three around the
/// centroid: twelve in all, once the corners are left out (the simplifier
/// only ever keeps source vertices, so they are on the source).
const LATTICE: usize = 4;

/// What a measured deviation is multiplied by before it is recorded, to cover
/// the maximum falling between samples. On a sphere a lattice of four finds
/// at least 94% of a triangle's true deviation (the worst case is a
/// circumcentre midway between lattice points); the factor allows for
/// surfaces less regular than that.
pub(crate) const SAFETY: f64 = 1.25;

/// The error, as a multiple of the longest side of a source triangle, from
/// which the triangle's centroid and edge midpoints stop being measured and
/// its vertices alone speak for it.
///
/// The furthest point of a source surface from a coarse one is not always a
/// vertex: where a source edge crosses over a valley of the coarse surface,
/// it is the crossing point. But no point of a triangle is more than 0.58
/// of its longest side `l` from the nearest corner, so it is at most
/// `0.58·l` further from anything than the corners are. With the corners
/// found at distance `d ≥ 2.5·l`, the recorded `1.25·d` is at least
/// `d + 0.625·l`: the margin of [`SAFETY`] alone covers every point of the
/// triangle. Below that it does not, and on a rough mesh vertices alone
/// were found to undershoot the true distance by 30%.
pub(crate) const BETWEEN_VERTICES: f64 = 2.5;

/// The squared distance from `p` to triangle `t`, by classifying `p` against
/// the triangle's seven Voronoi regions (three corners, three edges, the
/// face) as in Ericson's *Real-Time Collision Detection*, 5.1.5.
pub(crate) fn point_triangle_dist_sq(p: P3, t: &[P3; 3]) -> f64 {
    let [a, b, c] = *t;
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return len_sq(ap);
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return len_sq(bp);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return len_sq(sub(ap, scale(ab, v)));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return len_sq(cp);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return len_sq(sub(ap, scale(ac, w)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return len_sq(sub(bp, scale(sub(c, b), w)));
    }
    let n = cross(ab, ac);
    let n2 = len_sq(n);
    if n2 <= 0.0 {
        // No area and yet no edge region claimed the point: only rounding
        // gets here. The nearest corner is right to within that rounding.
        return len_sq(ap).min(len_sq(bp)).min(len_sq(cp));
    }
    let h = dot(ap, n);
    h * h / n2
}

struct Node {
    min: P3,
    max: P3,
    /// A leaf holds triangles `a .. a + b`; an inner node has children `a`
    /// and `b`.
    a: u32,
    b: u32,
    leaf: bool,
}

/// Triangles in a bounding-box tree, for nearest-point queries.
pub(crate) struct TriSet {
    /// Each triangle with the index it was given under, in tree order.
    tris: Vec<([P3; 3], u32)>,
    nodes: Vec<Node>,
}

const LEAF: usize = 4;

fn box_dist_sq(p: P3, min: P3, max: P3) -> f64 {
    let mut d = 0.0;
    for k in 0..3 {
        let e = (min[k] - p[k]).max(p[k] - max[k]).max(0.0);
        d += e * e;
    }
    d
}

impl TriSet {
    pub fn new(tris: impl IntoIterator<Item = [P3; 3]>) -> Self {
        let mut tris: Vec<([P3; 3], u32)> = tris.into_iter().zip(0..).collect();
        let mut nodes = Vec::with_capacity(tris.len() / 2 + 1);
        if !tris.is_empty() {
            let n = tris.len();
            Self::build(&mut tris, 0, n, &mut nodes);
        }
        Self { tris, nodes }
    }

    /// Builds the node for `tris[start..end]`, splitting at the median
    /// centroid along the longest axis, and returns its index.
    fn build(tris: &mut [([P3; 3], u32)], start: usize, end: usize, nodes: &mut Vec<Node>) -> u32 {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        let mut cmin = min;
        let mut cmax = max;
        for (t, _) in &tris[start..end] {
            let mut c = [0.0; 3];
            for p in t {
                for k in 0..3 {
                    min[k] = min[k].min(p[k]);
                    max[k] = max[k].max(p[k]);
                    c[k] += p[k];
                }
            }
            for k in 0..3 {
                cmin[k] = cmin[k].min(c[k]);
                cmax[k] = cmax[k].max(c[k]);
            }
        }
        let id = nodes.len() as u32;
        nodes.push(Node {
            min,
            max,
            a: start as u32,
            b: (end - start) as u32,
            leaf: true,
        });
        if end - start > LEAF {
            let mut axis = 0;
            for k in 1..3 {
                if cmax[k] - cmin[k] > cmax[axis] - cmin[axis] {
                    axis = k;
                }
            }
            let mid = (end - start) / 2;
            let key = |t: &([P3; 3], u32)| t.0[0][axis] + t.0[1][axis] + t.0[2][axis];
            tris[start..end].select_nth_unstable_by(mid, |x, y| key(x).total_cmp(&key(y)));
            let left = Self::build(tris, start, start + mid, nodes);
            let right = Self::build(tris, start + mid, end, nodes);
            let node = &mut nodes[id as usize];
            node.a = left;
            node.b = right;
            node.leaf = false;
        }
        id
    }

    /// The squared distance from `p` to the nearest point of any triangle,
    /// and which triangle that is; infinite when there are none.
    pub fn nearest(&self, p: P3) -> (f64, u32) {
        let mut best = f64::INFINITY;
        let mut which = u32::MAX;
        if self.nodes.is_empty() {
            return (best, which);
        }
        // Halving a set at every level keeps the tree's depth near log₂ of
        // its size, so 64 entries are enough for any set that fits in memory.
        let mut stack = [(0.0f64, 0u32); 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (d, id) = stack[top];
            if d > best {
                continue;
            }
            let node = &self.nodes[id as usize];
            if node.leaf {
                for (t, id) in &self.tris[node.a as usize..(node.a + node.b) as usize] {
                    let d = point_triangle_dist_sq(p, t);
                    // Ties go to the lower index, so the answer does not
                    // depend on the order the tree happens to be walked in.
                    if d < best || (d == best && *id < which) {
                        best = d;
                        which = *id;
                    }
                }
            } else {
                let l = &self.nodes[node.a as usize];
                let r = &self.nodes[node.b as usize];
                let dl = box_dist_sq(p, l.min, l.max);
                let dr = box_dist_sq(p, r.min, r.max);
                // The nearer child is pushed last so it is searched first
                // and the farther one is usually pruned.
                let (near, far) = if dl <= dr {
                    ((dl, node.a), (dr, node.b))
                } else {
                    ((dr, node.b), (dl, node.a))
                };
                if far.0 <= best && top + 2 <= stack.len() {
                    stack[top] = far;
                    top += 1;
                }
                if near.0 <= best && top < stack.len() {
                    stack[top] = near;
                    top += 1;
                }
            }
        }
        (best, which)
    }
}

/// The largest squared distance from the lattice points of `triangles` to
/// `source`: the new-surface-to-source half of the measure.
pub(crate) fn lattice_deviation_sq(
    source: &TriSet,
    triangles: impl Iterator<Item = [P3; 3]>,
) -> f64 {
    let n = LATTICE;
    let mut worst = 0.0f64;
    for [a, b, c] in triangles {
        for i in 0..=n {
            for j in 0..=n - i {
                let k = n - i - j;
                // The corners are source vertices: distance zero.
                if i == n || j == n || k == n {
                    continue;
                }
                let p = scale(
                    add(
                        add(scale(a, i as f64), scale(b, j as f64)),
                        scale(c, k as f64),
                    ),
                    1.0 / n as f64,
                );
                worst = worst.max(source.nearest(p).0);
            }
        }
    }
    worst
}

/// A triangle's corners in ascending order, to compare triangles as sets.
pub(crate) fn sorted3(t: [u32; 3]) -> [u32; 3] {
    let mut s = t;
    s.sort_unstable();
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    fn random_point(rng: &mut Rng, s: f32) -> P3 {
        let p = rng.in_sphere() * s;
        [p.x as f64, p.y as f64, p.z as f64]
    }

    /// The nearest point of a triangle minimises a convex function over it,
    /// so a fine enough grid of barycentric samples gets as close as the
    /// grid's spacing allows. Compare against that.
    #[test]
    fn point_triangle_distance_matches_dense_sampling() {
        let mut rng = Rng::new(3);
        for _ in 0..300 {
            let t = [
                random_point(&mut rng, 1.0),
                random_point(&mut rng, 1.0),
                random_point(&mut rng, 1.0),
            ];
            let p = random_point(&mut rng, 2.0);
            let n = 120;
            let mut best = f64::INFINITY;
            for i in 0..=n {
                for j in 0..=n - i {
                    let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                    let q = add(
                        add(scale(t[0], 1.0 - u - v), scale(t[1], u)),
                        scale(t[2], v),
                    );
                    best = best.min(len_sq(sub(p, q)));
                }
            }
            let exact = point_triangle_dist_sq(p, &t).sqrt();
            // Never further than the best sample, and within one grid step
            // (the triangle's sides are at most 2 long) of it.
            assert!(exact <= best.sqrt() + 1e-12);
            assert!(best.sqrt() - exact < 2.0 * 2.0 / n as f64);
        }
    }

    #[test]
    fn degenerate_triangles_measure_as_segments_and_points() {
        let seg = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
        assert!((point_triangle_dist_sq([1.0, 3.0, 0.0], &seg) - 9.0).abs() < 1e-12);
        assert!((point_triangle_dist_sq([5.0, 0.0, 4.0], &seg) - 25.0).abs() < 1e-12);
        let point = [[1.0, 1.0, 1.0]; 3];
        assert!((point_triangle_dist_sq([1.0, 1.0, 3.0], &point) - 4.0).abs() < 1e-12);
    }

    #[test]
    fn tree_agrees_with_checking_every_triangle() {
        let mut rng = Rng::new(5);
        let tris: Vec<[P3; 3]> = (0..400)
            .map(|_| {
                let c = random_point(&mut rng, 10.0);
                [
                    add(c, random_point(&mut rng, 1.0)),
                    add(c, random_point(&mut rng, 1.0)),
                    add(c, random_point(&mut rng, 1.0)),
                ]
            })
            .collect();
        let set = TriSet::new(tris.iter().copied());
        for _ in 0..500 {
            let p = random_point(&mut rng, 14.0);
            let mut brute = (f64::INFINITY, u32::MAX);
            for (i, t) in tris.iter().enumerate() {
                let d = point_triangle_dist_sq(p, t);
                if d < brute.0 {
                    brute = (d, i as u32);
                }
            }
            assert_eq!(set.nearest(p), brute);
        }
        assert_eq!(
            TriSet::new(Vec::new()).nearest([0.0; 3]),
            (f64::INFINITY, u32::MAX)
        );
    }

    /// A square pyramid over its base: the apex is `h` above the base, so
    /// the base is exactly `h` from the pyramid's faces at its centre — which
    /// is not a lattice point of either base triangle, but the midpoint of
    /// their shared diagonal is, and it is the same place.
    #[test]
    fn lattice_finds_the_height_of_a_flattened_pyramid() {
        let h = 0.37f64;
        let p = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.5, 0.5, h],
        ];
        let tri = |t: [usize; 3]| [p[t[0]], p[t[1]], p[t[2]]];
        let pyramid = TriSet::new([[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]].map(tri));
        let base = [[0, 1, 2], [0, 2, 3]].map(tri);
        // The centre of the base is below the apex, and its nearest point
        // on the pyramid is on a slanted face: h·cos(slope), where the face
        // rises h over a run of 0.5.
        let expect = h * 0.5 / (0.25 + h * h).sqrt();
        let found = lattice_deviation_sq(&pyramid, base.into_iter()).sqrt();
        assert!((found - expect).abs() < 1e-12, "{found} vs {expect}");
        // The other way: the apex is h above the base.
        let base_set = TriSet::new(base);
        assert!((base_set.nearest(p[4]).0.sqrt() - h).abs() < 1e-12);
        // A surface is at distance zero from itself.
        assert_eq!(lattice_deviation_sq(&base_set, base.into_iter()), 0.0);
    }
}
