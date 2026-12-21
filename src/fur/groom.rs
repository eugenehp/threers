//! Grooming grown strands ([`HairStrands`]): guide curves to follow, and a
//! comb, as XGen and Yeti groom hair — a few hand-placed curves give the
//! flow, and thousands of strands take their shape from the nearest ones.
//!
//! Both keep each strand's root and length: they change where a strand goes,
//! not where it grows or how long it is.

use super::strands::HairStrands;
use crate::math::Vector3;

/// A guide curve: points from the root out, in the same space as the strands.
#[derive(Debug, Clone, PartialEq)]
pub struct HairGuide {
    pub points: Vec<Vector3>,
}

impl HairGuide {
    pub fn new(points: Vec<Vector3>) -> Self {
        Self { points }
    }

    /// Its length along the curve.
    pub fn length(&self) -> f32 {
        self.points.windows(2).map(|w| (w[1] - w[0]).length()).sum()
    }

    /// The point `t` of the way along it (0 the root, 1 the tip), by length.
    pub fn at(&self, t: f32) -> Vector3 {
        let total = self.length();
        if self.points.len() < 2 || total <= 0.0 {
            return self.points.first().copied().unwrap_or(Vector3::ZERO);
        }
        let mut want = t.clamp(0.0, 1.0) * total;
        for w in self.points.windows(2) {
            let l = (w[1] - w[0]).length();
            if want <= l || l <= 0.0 {
                return if l > 0.0 {
                    w[0].lerp(w[1], want / l)
                } else {
                    w[0]
                };
            }
            want -= l;
        }
        *self.points.last().unwrap()
    }
}

impl HairStrands {
    /// Reshape every strand after the guides nearest its root: each guide's
    /// shape (from its own root, per unit of its length), blended by inverse
    /// square distance over the `neighbours` nearest, at the strand's length
    /// from the strand's root. `amount` 1 takes the guides' shape outright,
    /// 0 leaves the strand as grown.
    pub fn follow_guides(&mut self, guides: &[HairGuide], neighbours: usize, amount: f32) {
        let guides: Vec<&HairGuide> = guides
            .iter()
            .filter(|g| g.points.len() >= 2 && g.length() > 0.0)
            .collect();
        if guides.is_empty() || amount <= 0.0 {
            return;
        }
        let k = neighbours.clamp(1, guides.len());
        let n = self.segments + 1;
        for s in 0..self.points.len() / n {
            let strand = &self.points[s * n..(s + 1) * n];
            let root = strand[0];
            let length: f32 = strand.windows(2).map(|w| (w[1] - w[0]).length()).sum();
            let mut near: Vec<(f32, &HairGuide)> = guides
                .iter()
                .map(|g| ((g.points[0] - root).length_sq(), *g))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            near.truncate(k);
            let weights: Vec<f32> = near.iter().map(|(d2, _)| 1.0 / (d2 + 1e-8)).collect();
            let total: f32 = weights.iter().sum();
            let mut shaped = Vec::with_capacity(n);
            for j in 0..n {
                let t = j as f32 / (n - 1).max(1) as f32;
                let mut offset = Vector3::ZERO;
                for ((_, g), w) in near.iter().zip(&weights) {
                    offset = offset + (g.at(t) - g.points[0]) * (w / (total * g.length()));
                }
                shaped.push(root + offset * length);
            }
            let out = &mut self.points[s * n..(s + 1) * n];
            for (p, q) in out.iter_mut().zip(shaped) {
                *p = p.lerp(q, amount.min(1.0));
            }
            restore_length(out, length);
        }
    }

    /// Comb every strand toward `direction(root)`: each piece turns toward
    /// it, more toward the tip, by up to `amount` (1 lays the tips along the
    /// direction; 0 leaves them). The direction is taken in the strand's own
    /// tangent plane, so a strand is laid along its surface, not into it.
    pub fn comb(&mut self, direction: impl Fn(Vector3) -> Vector3, amount: f32) {
        let n = self.segments + 1;
        for s in 0..self.points.len() / n {
            let normal = self
                .normals
                .get(s)
                .copied()
                .unwrap_or(Vector3::new(0.0, 1.0, 0.0));
            let strand = &mut self.points[s * n..(s + 1) * n];
            let root = strand[0];
            let d = direction(root);
            // Along the surface, lifted a little off it so it does not lie in it.
            let along = d - normal * d.dot(normal);
            if along.length_sq() < 1e-12 {
                continue;
            }
            let target = (along.normalize() + normal * 0.15).normalize();
            let mut at = root;
            let mut prev = root;
            for (j, s) in strand.iter_mut().enumerate().take(n).skip(1) {
                let piece = *s - prev;
                prev = *s;
                let l = piece.length();
                if l <= 0.0 {
                    *s = at;
                    continue;
                }
                let t = j as f32 / (n - 1) as f32;
                let w = (amount * t.sqrt()).clamp(0.0, 1.0);
                let dir = (piece * (1.0 / l)).lerp(target, w).normalize();
                at = at + dir * l;
                *s = at;
            }
        }
    }
}

/// Rescale a strand's pieces (keeping their directions) so it is `length`
/// long again: blending shapes shortens a curve.
fn restore_length(strand: &mut [Vector3], length: f32) {
    let now: f32 = strand.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    if now <= 0.0 || length <= 0.0 {
        return;
    }
    let k = length / now;
    let root = strand[0];
    let mut at = root;
    let mut prev = root;
    for p in strand.iter_mut().skip(1) {
        let piece = *p - prev;
        prev = *p;
        at = at + piece * k;
        *p = at;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strands in a row along X, straight up, 1 long, roots at x = 0..9.
    fn row() -> HairStrands {
        let segments = 6;
        let mut points = Vec::new();
        for s in 0..10 {
            for j in 0..=segments {
                points.push(Vector3::new(s as f32, j as f32 / segments as f32, 0.0));
            }
        }
        HairStrands {
            segments,
            points,
            tints: vec![[1.0; 3]; 10],
            randoms: vec![0.5; 10],
            normals: vec![Vector3::new(0.0, 1.0, 0.0); 10],
            lengths: vec![1.0; 10],
        }
    }

    fn length(s: &[Vector3]) -> f32 {
        s.windows(2).map(|w| (w[1] - w[0]).length()).sum()
    }

    #[test]
    fn strands_take_their_nearest_guides_shape() {
        let mut h = row();
        // Left guide bends to -Z, right to +X.
        let left = HairGuide::new(vec![
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 1.0, -1.0),
        ]);
        let right = HairGuide::new(vec![
            Vector3::new(9.0, 0.0, 0.0),
            Vector3::new(9.0, 2.0, 0.0),
            Vector3::new(11.0, 2.0, 0.0),
        ]);
        h.follow_guides(&[left, right], 2, 1.0);
        for s in 0..10 {
            let strand = h.strand(s);
            assert!(
                (strand[0] - Vector3::new(s as f32, 0.0, 0.0)).length() < 1e-6,
                "the root moved"
            );
            assert!(
                (length(strand) - 1.0).abs() < 1e-4,
                "strand {s} is {} long",
                length(strand)
            );
        }
        let (a, b) = (h.strand(0), h.strand(9));
        // Each end strand is its guide's shape, scaled to its length.
        assert!(
            a.last().unwrap().z < -0.45,
            "the left strand does not bend back: {:?}",
            a.last()
        );
        assert!(
            b.last().unwrap().x > 9.45,
            "the right strand does not bend right: {:?}",
            b.last()
        );
        // Between, a blend: the middle strand goes back and right a little.
        let m = h.strand(5).last().unwrap();
        assert!(
            m.z < 0.0 && m.x > 5.0,
            "the middle strand {m:?} is no blend"
        );
    }

    #[test]
    fn a_comb_lays_strands_its_way() {
        let mut h = row();
        h.comb(|_| Vector3::new(0.0, 0.0, 1.0), 1.0);
        for s in 0..10 {
            let strand = h.strand(s);
            assert!((length(strand) - 1.0).abs() < 1e-4);
            let tip = strand[strand.len() - 1] - strand[strand.len() - 2];
            assert!(tip.normalize().z > 0.95, "strand {s}'s tip points {tip:?}");
            assert!(
                strand.iter().all(|p| p.y >= -1e-6),
                "a strand combed into its surface"
            );
        }
        // Half a comb leaves the tips between.
        let mut half = row();
        half.comb(|_| Vector3::new(0.0, 0.0, 1.0), 0.5);
        let tip = half.strand(0)[6] - half.strand(0)[5];
        assert!(
            tip.normalize().z > 0.3 && tip.normalize().y > 0.3,
            "half a comb: {tip:?}"
        );
    }
}
