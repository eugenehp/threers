//! A mesh to touch: where a ray meets it, and what is round a place on it.

use super::{times, BrushError};
use crate::core::BufferGeometry;
use crate::math::Vector3;
use crate::utils::weld::weld;

/// Where a mesh was touched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub at: Vector3,
    pub normal: Vector3,
    /// The triangle, and the shares of its three corners.
    pub triangle: usize,
    pub shares: [f32; 3],
}

/// A mesh whose vertices in one place are one point, with boxes round its
/// triangles to find them by.
#[derive(Debug, Clone)]
pub struct Surface {
    pub(crate) points: Vec<Vector3>,
    pub(crate) normals: Vec<Vector3>,
    /// One that is gone has its first corner at `u32::MAX`.
    pub(crate) triangles: Vec<[u32; 3]>,
    /// The triangles at each point.
    pub(crate) around: Vec<Vec<u32>>,
    /// Which point each vertex of the geometry is.
    pub(crate) of: Vec<u32>,
    boxes: Vec<Node>,
    order: Vec<u32>,
}

#[derive(Debug, Clone, Copy)]
struct Node {
    lo: Vector3,
    hi: Vector3,
    /// Its first half's number, or the first of its triangles.
    first: u32,
    /// How many triangles it has; 0 where it has halves.
    count: u32,
}

pub(crate) const GONE: u32 = u32::MAX;

impl Surface {
    pub fn new(geometry: &BufferGeometry) -> Result<Surface, BrushError> {
        let fail = |m: &str| Err(BrushError(m.into()));
        let Some(all) = geometry.positions() else {
            return fail("the mesh has no positions");
        };
        let all: Vec<[f32; 3]> = all.map(|p| p.to_array()).collect();
        if all.iter().flatten().any(|c| !c.is_finite()) {
            return fail("the mesh has a place that is no number");
        }
        let (of, first) = weld(&all);
        let place = |&i: &u32| {
            let [x, y, z] = all[i as usize];
            Vector3::new(x, y, z)
        };
        let points: Vec<Vector3> = first.iter().map(place).collect();
        // Those without size stay, as `GONE`: numbers are the geometry's.
        let triangles: Vec<[u32; 3]> = (0..geometry.triangle_count())
            .map(|t| {
                let t = geometry.triangle(t).map(|i| of[i as usize]);
                if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
                    [GONE; 3]
                } else {
                    t
                }
            })
            .collect();
        if triangles.iter().all(|t| t[0] == GONE) {
            return fail("the mesh has no triangles");
        }
        let mut s = Surface {
            normals: vec![Vector3::ZERO; points.len()],
            points,
            triangles,
            around: Vec::new(),
            of,
            boxes: Vec::new(),
            order: Vec::new(),
        };
        s.link();
        Ok(s)
    }

    /// Everything worked out from the points and triangles, again.
    pub(super) fn link(&mut self) {
        self.around = vec![Vec::new(); self.points.len()];
        for (n, t) in self.triangles.iter().enumerate().filter(|t| t.1[0] != GONE) {
            t.iter()
                .for_each(|&i| self.around[i as usize].push(n as u32));
        }
        self.normals.resize(self.points.len(), Vector3::ZERO);
        for i in 0..self.points.len() {
            self.normals[i] = self.normal(i);
        }
        self.build();
    }

    pub(crate) fn corners(&self, t: usize) -> [Vector3; 3] {
        self.triangles[t].map(|i| self.points[i as usize])
    }

    /// Straight out at a point, its triangles weighing by their size.
    pub(super) fn normal(&self, i: usize) -> Vector3 {
        let sum = self.around[i].iter().fold(Vector3::ZERO, |s, &t| {
            let [a, b, c] = self.corners(t as usize);
            s + (b - a).cross(c - a)
        });
        let l = sum.length();
        if l > 0.0 {
            sum * (1.0 / l)
        } else {
            self.normals[i]
        }
    }

    pub(super) fn build(&mut self) {
        let live = |t: &u32| self.triangles[*t as usize][0] != GONE;
        self.order = (0..self.triangles.len() as u32).filter(live).collect();
        let middles: Vec<Vector3> = (0..self.triangles.len())
            .map(|t| {
                if self.triangles[t][0] == GONE {
                    return Vector3::ZERO;
                }
                let [a, b, c] = self.corners(t);
                a + b + c
            })
            .collect();
        let none = Node {
            lo: Vector3::ZERO,
            hi: Vector3::ZERO,
            first: 0,
            count: 0,
        };
        self.boxes = vec![none];
        let mut stack = vec![(0usize, 0usize, self.order.len())];
        while let Some((node, from, to)) = stack.pop() {
            if to - from <= 6 {
                self.boxes[node].first = from as u32;
                self.boxes[node].count = (to - from) as u32;
                continue;
            }
            let own = &mut self.order[from..to];
            let (mut lo, mut hi) = (middles[own[0] as usize], middles[own[0] as usize]);
            for &t in own.iter() {
                lo = lo.min(middles[t as usize]);
                hi = hi.max(middles[t as usize]);
            }
            let wide = hi - lo;
            let pick: fn(Vector3) -> f32 = if wide.x >= wide.y && wide.x >= wide.z {
                |p| p.x
            } else if wide.y >= wide.z {
                |p| p.y
            } else {
                |p| p.z
            };
            let half = own.len() / 2;
            own.select_nth_unstable_by(half, |a, b| {
                pick(middles[*a as usize]).total_cmp(&pick(middles[*b as usize]))
            });
            let first = self.boxes.len();
            self.boxes[node].first = first as u32;
            self.boxes.extend([none; 2]);
            stack.push((first, from, from + half));
            stack.push((first + 1, from + half, to));
        }
        self.refit();
    }

    /// The boxes round the triangles where they are now.
    pub(super) fn refit(&mut self) {
        for n in (0..self.boxes.len()).rev() {
            let b = self.boxes[n];
            let (mut lo, mut hi);
            if b.count > 0 {
                let max = f32::MAX;
                (lo, hi) = (Vector3::new(max, max, max), Vector3::new(-max, -max, -max));
                for k in b.first..b.first + b.count {
                    let t = self.order[k as usize] as usize;
                    if self.triangles[t][0] == GONE {
                        continue;
                    }
                    for p in self.corners(t) {
                        (lo, hi) = (lo.min(p), hi.max(p));
                    }
                }
            } else {
                let (a, c) = (
                    self.boxes[b.first as usize],
                    self.boxes[b.first as usize + 1],
                );
                (lo, hi) = (a.lo.min(c.lo), a.hi.max(c.hi));
            }
            (self.boxes[n].lo, self.boxes[n].hi) = (lo, hi);
        }
    }

    /// Where a ray first meets the mesh, from either side.
    pub fn cast(&self, origin: Vector3, way: Vector3) -> Option<Touch> {
        let mut best: Option<(f32, usize, f32, f32)> = None;
        let mut stack = vec![0u32];
        let over = Vector3::new(1.0 / way.x, 1.0 / way.y, 1.0 / way.z);
        while let Some(n) = stack.pop() {
            let b = self.boxes[n as usize];
            let (s, t) = (times(b.lo - origin, over), times(b.hi - origin, over));
            // Nothing times no end is no number: a ray along a pair of the
            // box's faces that starts level with one of them, which is
            // between the two for as long as it goes.
            let span = |s: f32, t: f32| {
                if s.is_nan() || t.is_nan() {
                    (f32::NEG_INFINITY, f32::INFINITY)
                } else {
                    (s.min(t), s.max(t))
                }
            };
            let (x, y, z) = (span(s.x, t.x), span(s.y, t.y), span(s.z, t.z));
            let least = x.0.max(y.0).max(z.0).max(0.0);
            let most = x.1.min(y.1).min(z.1);
            if least > most * (1.0 + 1e-6) || best.is_some_and(|b| least > b.0) {
                continue;
            }
            if b.count == 0 {
                stack.extend([b.first, b.first + 1]);
                continue;
            }
            for k in b.first..b.first + b.count {
                let t = self.order[k as usize] as usize;
                if self.triangles[t][0] == GONE {
                    continue;
                }
                let [a, b, c] = self.corners(t);
                let (e, f) = (b - a, c - a);
                let h = way.cross(f);
                let det = e.dot(h);
                if det == 0.0 {
                    continue;
                }
                let s = origin - a;
                let u = s.dot(h) / det;
                let g = s.cross(e);
                let v = way.dot(g) / det;
                let far = f.dot(g) / det;
                let on = u >= -1e-6 && v >= -1e-6 && u + v <= 1.0 + 1e-6;
                if on && far > 0.0 && best.is_none_or(|b| far < b.0) {
                    best = Some((far, t, u, v));
                }
            }
        }
        best.map(|(_, t, u, v)| self.touch(t, [1.0 - u - v, u, v]))
    }

    /// The nearest place on the mesh.
    pub fn nearest(&self, p: Vector3) -> Touch {
        let off = |n: u32| {
            let b = self.boxes[n as usize];
            (b.lo - p).max(p - b.hi).max(Vector3::ZERO).length_sq()
        };
        let mut best = (f32::INFINITY, self.order[0] as usize, [1.0, 0.0, 0.0]);
        let mut stack = vec![(off(0), 0u32)];
        while let Some((d, n)) = stack.pop() {
            if d >= best.0 {
                continue;
            }
            let b = self.boxes[n as usize];
            if b.count == 0 {
                let mut two = [(off(b.first), b.first), (off(b.first + 1), b.first + 1)];
                if two[0].0 < two[1].0 {
                    two.swap(0, 1);
                }
                stack.extend(two);
                continue;
            }
            for k in b.first..b.first + b.count {
                let t = self.order[k as usize] as usize;
                if self.triangles[t][0] == GONE {
                    continue;
                }
                let c = self.corners(t);
                let s = shares(p, c);
                let d = (c[0] * s[0] + c[1] * s[1] + c[2] * s[2] - p).length_sq();
                if d < best.0 {
                    best = (d, t, s);
                }
            }
        }
        self.touch(best.1, best.2)
    }

    fn touch(&self, t: usize, shares: [f32; 3]) -> Touch {
        let [a, b, c] = self.corners(t);
        Touch {
            at: a * shares[0] + b * shares[1] + c * shares[2],
            normal: (b - a).cross(c - a).normalize(),
            triangle: t,
            shares,
        }
    }

    /// The triangles nearer to a place than `radius` that hang together with
    /// the one there, so that a thin sheet is touched on one side only.
    pub(super) fn patch(&self, touch: &Touch, radius: f32) -> Vec<usize> {
        let mut out = vec![touch.triangle];
        let mut seen = std::collections::HashSet::from([touch.triangle]);
        let mut n = 0;
        while n < out.len() {
            for &i in &self.triangles[out[n]] {
                for &t in &self.around[i as usize] {
                    let t = t as usize;
                    if seen.contains(&t) {
                        continue;
                    }
                    let c = self.corners(t);
                    let s = shares(touch.at, c);
                    let q = c[0] * s[0] + c[1] * s[1] + c[2] * s[2];
                    if q.distance_to(touch.at) < radius {
                        seen.insert(t);
                        out.push(t);
                    }
                }
            }
            n += 1;
        }
        out
    }

    /// The points of a patch nearer than `radius`, and how far they are.
    pub(super) fn points_of(&self, patch: &[usize], at: Vector3, radius: f32) -> Vec<(u32, f32)> {
        let mut all: Vec<u32> = patch.iter().flat_map(|&t| self.triangles[t]).collect();
        all.sort_unstable();
        all.dedup();
        all.into_iter()
            .map(|i| (i, self.points[i as usize].distance_to(at)))
            .filter(|p| p.1 < radius)
            .collect()
    }

    /// The other points on the triangles at one.
    pub(crate) fn neighbours(&self, i: u32) -> Vec<u32> {
        let mut all: Vec<u32> = self.around[i as usize]
            .iter()
            .flat_map(|&t| self.triangles[t as usize])
            .filter(|&j| j != i)
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }
}

/// The shares of a triangle's corners in its place nearest to `p`.
fn shares(p: Vector3, [a, b, c]: [Vector3; 3]) -> [f32; 3] {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3).max(f32::MIN_POSITIVE);
        return [1.0 - v, v, 0.0];
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6).max(f32::MIN_POSITIVE);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(f32::MIN_POSITIVE);
        return [0.0, 1.0 - w, w];
    }
    let sum = (va + vb + vc).max(f32::MIN_POSITIVE);
    [va / sum, vb / sum, vc / sum]
}
