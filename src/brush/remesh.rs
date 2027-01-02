//! Triangles split and joined under a brush, so that a mesh has enough of
//! them where it is pulled out and no more where it is smooth.

use super::surface::{Surface, GONE};

impl Surface {
    /// Makes the sides of triangles in a patch about `size` long.
    pub(super) fn refine(&mut self, patch: &[usize], size: f32, mask: &mut Vec<f32>) {
        let mut patch = patch.to_vec();
        for _ in 0..3 {
            let before = patch.len();
            for n in 0..patch.len() {
                let t = self.triangles[patch[n]];
                if t[0] == GONE {
                    continue;
                }
                let long = (0..3)
                    .map(|k| (self.far(t[k], t[(k + 1) % 3]), k))
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap();
                if long.0 > 1.4 * size {
                    let new = self.split(t[long.1], t[(long.1 + 1) % 3], mask);
                    patch.extend(new);
                }
            }
            if patch.len() == before {
                break;
            }
        }
        for &t in &patch {
            let t = self.triangles[t];
            if t[0] == GONE {
                continue;
            }
            for k in 0..3 {
                if self.far(t[k], t[(k + 1) % 3]) < 0.6 * size {
                    self.join(t[k], t[(k + 1) % 3]);
                    break;
                }
            }
        }
        for &t in &patch {
            let t = self.triangles[t];
            if t[0] != GONE {
                for k in 0..3 {
                    self.flip(t[k], t[(k + 1) % 3]);
                }
            }
        }
    }

    fn far(&self, a: u32, b: u32) -> f32 {
        self.points[a as usize].distance_to(self.points[b as usize])
    }

    /// The triangles on both sides of an edge.
    fn sides(&self, a: u32, b: u32) -> Vec<u32> {
        let all = self.around[a as usize].iter().copied();
        all.filter(|&t| self.triangles[t as usize].contains(&b))
            .collect()
    }

    /// A point in the middle of an edge. Gives the new triangles.
    fn split(&mut self, a: u32, b: u32, mask: &mut Vec<f32>) -> Vec<usize> {
        let m = self.points.len() as u32;
        // On the round through both ends, rather than on the line.
        let [p, q] = [a, b].map(|i| self.points[i as usize]);
        let [n, o] = [a, b].map(|i| self.normals[i as usize]);
        let mut middle = (p + q) * 0.5;
        if n.dot(o) > 0.5 {
            middle = middle + (n * n.dot(p - middle) + o * o.dot(q - middle)) * 0.25;
        }
        self.points.push(middle);
        self.normals.push((n + o).normalize());
        mask.push(0.5 * (mask[a as usize] + mask[b as usize]));
        self.around.push(Vec::new());
        let mut new = Vec::new();
        for t in self.sides(a, b) {
            let old = self.triangles[t as usize];
            let n = self.triangles.len() as u32;
            self.triangles.push(old.map(|i| if i == a { m } else { i }));
            self.triangles[t as usize] = old.map(|i| if i == b { m } else { i });
            let c = old.into_iter().find(|i| *i != a && *i != b).unwrap();
            let at_b = &mut self.around[b as usize];
            at_b.iter_mut().filter(|x| **x == t).for_each(|x| *x = n);
            self.around[c as usize].push(n);
            self.around[m as usize].extend([t, n]);
            new.push(n as usize);
        }
        new
    }

    /// Whether an edge of the mesh ends at a point, or three triangles share
    /// one there.
    fn open(&self, i: u32) -> bool {
        self.neighbours(i)
            .iter()
            .any(|&j| self.sides(i, j).len() != 2)
    }

    /// Makes an edge's ends one point, unless that would fold the mesh or
    /// close a hole.
    fn join(&mut self, a: u32, b: u32) {
        let sides = self.sides(a, b);
        if sides.len() != 2 || self.open(a) || self.open(b) {
            return;
        }
        let (na, nb) = (self.neighbours(a), self.neighbours(b));
        let shared = na.iter().filter(|i| nb.contains(i)).count();
        if shared != 2 || na.len() + nb.len() < 9 {
            return;
        }
        let middle = (self.points[a as usize] + self.points[b as usize]) * 0.5;
        for &i in &[a, b] {
            for &t in &self.around[i as usize] {
                if sides.contains(&t) {
                    continue;
                }
                let was = self.corners(t as usize);
                let t = self.triangles[t as usize];
                let is = [0, 1, 2].map(|k| if t[k] == i { middle } else { was[k] });
                let out = |[a, b, c]: [crate::math::Vector3; 3]| (b - a).cross(c - a);
                let (u, v) = (out(was), out(is));
                if u.dot(v) <= 0.3 * u.length() * v.length() {
                    return;
                }
            }
        }
        for &t in &sides {
            for i in self.triangles[t as usize] {
                self.around[i as usize].retain(|x| *x != t);
            }
            self.triangles[t as usize] = [GONE; 3];
        }
        let moved = std::mem::take(&mut self.around[b as usize]);
        for &t in &moved {
            let t = &mut self.triangles[t as usize];
            *t = t.map(|i| if i == b { a } else { i });
        }
        self.around[a as usize].extend(moved);
        self.points[a as usize] = middle;
    }

    /// Turns an edge over where that makes its two triangles rounder.
    fn flip(&mut self, a: u32, b: u32) {
        let sides = self.sides(a, b);
        let [s, t] = sides[..] else { return };
        let other = |t: u32| {
            let t = self.triangles[t as usize];
            t.into_iter().find(|i| *i != a && *i != b).unwrap()
        };
        let (c, d) = (other(s), other(t));
        if c == d || !self.sides(c, d).is_empty() {
            return;
        }
        // Delaunay's: the two angles across add up to more than half a turn.
        let angle = |at: u32| {
            let p = self.points[at as usize];
            let u = self.points[a as usize] - p;
            let v = self.points[b as usize] - p;
            (u.dot(v) / (u.length() * v.length()).max(1e-30))
                .clamp(-1.0, 1.0)
                .acos()
        };
        if angle(c) + angle(d) <= std::f32::consts::PI + 1e-3 {
            return;
        }
        let out = |t: [u32; 3]| {
            let [a, b, c] = t.map(|i| self.points[i as usize]);
            (b - a).cross(c - a)
        };
        let (old_s, old_t) = (self.triangles[s as usize], self.triangles[t as usize]);
        // In s, b becomes d, and in t, a becomes c: each keeps its turn.
        let new_s = old_s.map(|i| if i == b { d } else { i });
        let new_t = old_t.map(|i| if i == a { c } else { i });
        let was = (out(old_s) + out(old_t)).normalize();
        let fine = |t| {
            let o = out(t);
            o.dot(was) > 0.5 * o.length() && o.length() > 0.0
        };
        if !fine(new_s) || !fine(new_t) {
            return;
        }
        self.triangles[s as usize] = new_s;
        self.triangles[t as usize] = new_t;
        self.around[b as usize].retain(|x| *x != s);
        self.around[a as usize].retain(|x| *x != t);
        self.around[d as usize].push(s);
        self.around[c as usize].push(t);
    }
}
