//! A light tree: picking a light by how much it is likely to give the point
//! being shaded, rather than by how bright it is overall.
//!
//! A scene with thousands of lights — a city at night, a stadium, a string
//! of fairy lights — is hopeless with a global distribution: almost every
//! shadow ray goes to a light that is far away, or faces the other way, and
//! contributes nothing. Conty Estevez and Kulla (*Importance Sampling of Many
//! Lights with Adaptive Tree Splitting*, 2018), as Cycles 3.5 uses it:
//! a binary tree over the emitters, each node bounding its emitters'
//! positions (a box), their power, and the directions they emit in (a cone:
//! an axis, `θo` bounding the normals about it, `θe` the spread of emission
//! about each normal). From a point, each node gets an importance — power
//! over squared distance, times a bound on how much of the emission can
//! point there — and a light is picked by walking down the tree, choosing a
//! child in proportion to its importance. The probability of the pick is the
//! product of those choices, and is recomputed the same way for MIS when a
//! BSDF ray happens to hit an emitter ([`LightTree::pdf`]).
//!
//! The bounds are conservative, so a node's importance is zero only when
//! nothing under it can light the point: the estimator stays unbiased.
//! There is no receiver-normal term, so the same tree serves surfaces,
//! volumes and both sides of transmissive surfaces alike.

use crate::math::Vector3;
use std::f32::consts::PI;

/// The directions a set of emitters emit in: normals within `theta_o` of
/// `axis`, each emitting up to `theta_e` from its normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone {
    pub axis: Vector3,
    pub theta_o: f32,
    pub theta_e: f32,
}

impl Cone {
    /// Every direction: a point light, a two-sided emitter.
    pub const SPHERE: Cone = Cone {
        axis: Vector3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        theta_o: PI,
        theta_e: PI / 2.0,
    };

    /// A one-sided surface facing `normal`.
    pub fn surface(normal: Vector3) -> Self {
        Self {
            axis: normal,
            theta_o: 0.0,
            theta_e: PI / 2.0,
        }
    }

    /// The smallest cone (of this construction) holding both — Conty
    /// Estevez and Kulla's algorithm 1.
    pub fn union(self, other: Cone) -> Cone {
        let (a, b) = if other.theta_o > self.theta_o {
            (other, self)
        } else {
            (self, other)
        };
        let theta_e = a.theta_e.max(b.theta_e);
        let theta_d = a.axis.dot(b.axis).clamp(-1.0, 1.0).acos();
        if (theta_d + b.theta_o).min(PI) <= a.theta_o {
            return Cone {
                axis: a.axis,
                theta_o: a.theta_o,
                theta_e,
            };
        }
        let theta_o = 0.5 * (a.theta_o + theta_d + b.theta_o);
        if theta_o >= PI {
            return Cone {
                axis: a.axis,
                theta_o: PI,
                theta_e,
            };
        }
        let theta_r = theta_o - a.theta_o;
        let w = a.axis.cross(b.axis);
        if w.length_sq() < 1e-12 {
            // Opposite axes (equal ones were caught above): no plane to
            // rotate in, and no cone short of the sphere holds both.
            return Cone {
                axis: a.axis,
                theta_o: PI,
                theta_e,
            };
        }
        // Rotate a's axis towards b's by theta_r, in their plane.
        let w = w.normalize();
        let axis = a.axis * theta_r.cos() + w.cross(a.axis) * theta_r.sin();
        Cone {
            axis: axis.normalize(),
            theta_o: theta_o.min(PI),
            theta_e,
        }
    }
}

/// One emitter, as the tree sees it.
#[derive(Debug, Clone, Copy)]
pub struct LightItem {
    pub min: Vector3,
    pub max: Vector3,
    /// Roughly what it delivers at unit distance: intensity for a point or
    /// spot, radiance × area for a surface.
    pub energy: f32,
    pub cone: Cone,
}

/// A node. A leaf holds one item (`item`); an inner node its two children,
/// the left at the next index and the right at `right`.
#[derive(Debug, Clone, Copy)]
pub struct LightNode {
    pub min: Vector3,
    pub max: Vector3,
    pub energy: f32,
    pub cone: Cone,
    /// For an inner node, its right child; for a leaf, `u32::MAX`.
    pub right: u32,
    /// For a leaf, its item; for an inner node, `u32::MAX`.
    pub item: u32,
    pub parent: u32,
}

/// A light tree over some list of emitters; items keep their indices.
#[derive(Debug, Clone, Default)]
pub struct LightTree {
    pub nodes: Vec<LightNode>,
    /// Each item's leaf.
    pub leaf_of: Vec<u32>,
}

impl LightTree {
    pub fn build(items: &[LightItem]) -> Self {
        let mut tree = LightTree {
            nodes: Vec::with_capacity(items.len() * 2),
            leaf_of: vec![u32::MAX; items.len()],
        };
        if items.is_empty() {
            return tree;
        }
        let mut order: Vec<u32> = (0..items.len() as u32).collect();
        tree.build_node(items, &mut order, u32::MAX);
        tree
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn build_node(&mut self, items: &[LightItem], order: &mut [u32], parent: u32) -> u32 {
        let at = self.nodes.len() as u32;
        let mut min = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut max = -min;
        let mut energy = 0.0;
        let mut cone: Option<Cone> = None;
        for &i in order.iter() {
            let it = &items[i as usize];
            min = min.min(it.min);
            max = max.max(it.max);
            energy += it.energy;
            cone = Some(cone.map_or(it.cone, |c| c.union(it.cone)));
        }
        self.nodes.push(LightNode {
            min,
            max,
            energy,
            cone: cone.unwrap(),
            right: u32::MAX,
            item: u32::MAX,
            parent,
        });
        if order.len() == 1 {
            self.nodes[at as usize].item = order[0];
            self.leaf_of[order[0] as usize] = at;
            return at;
        }
        // Split at the median centroid along the widest extent of the
        // centroids.
        let mut cmin = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut cmax = -cmin;
        let centre = |i: u32| (items[i as usize].min + items[i as usize].max) * 0.5;
        for &i in order.iter() {
            cmin = cmin.min(centre(i));
            cmax = cmax.max(centre(i));
        }
        let e = cmax - cmin;
        let axis = if e.x >= e.y && e.x >= e.z {
            0
        } else if e.y >= e.z {
            1
        } else {
            2
        };
        let key = |i: u32| {
            let c = centre(i);
            [c.x, c.y, c.z][axis]
        };
        let mid = order.len() / 2;
        order.select_nth_unstable_by(mid, |&a, &b| key(a).total_cmp(&key(b)));
        let (left, right) = order.split_at_mut(mid);
        self.build_node(items, left, at);
        let r = self.build_node(items, right, at);
        self.nodes[at as usize].right = r;
        at
    }

    /// Node `n`'s importance for point `p`.
    pub fn importance(&self, n: u32, p: Vector3) -> f32 {
        importance(&self.nodes[n as usize], p)
    }

    /// Walk down from the root to an item, each child chosen in proportion
    /// to its importance for `p`, drawing a uniform number at each step from
    /// `rand`. Returns the item and the probability of having picked it;
    /// `None` when nothing in the tree can light `p`.
    pub fn sample(&self, p: Vector3, rand: &mut impl FnMut() -> f32) -> Option<(u32, f32)> {
        if self.nodes.is_empty() || importance(&self.nodes[0], p) <= 0.0 {
            return None;
        }
        let mut n = 0u32;
        let mut pdf = 1.0f32;
        loop {
            let node = &self.nodes[n as usize];
            if node.item != u32::MAX {
                return Some((node.item, pdf));
            }
            let (l, r) = (n + 1, node.right);
            let (il, ir) = (self.importance(l, p), self.importance(r, p));
            let total = il + ir;
            if total <= 0.0 || !total.is_finite() {
                return None;
            }
            let pl = il / total;
            if rand() < pl {
                n = l;
                pdf *= pl;
            } else {
                n = r;
                pdf *= 1.0 - pl;
            }
        }
    }

    /// The probability [`Self::sample`] picks `item` from `p`.
    pub fn pdf(&self, item: u32, p: Vector3) -> f32 {
        let Some(&leaf) = self.leaf_of.get(item as usize) else {
            return 0.0;
        };
        if leaf == u32::MAX {
            return 0.0;
        }
        let mut pdf = 1.0f32;
        let mut n = leaf;
        while n != 0 {
            let parent = self.nodes[n as usize].parent;
            let (l, r) = (parent + 1, self.nodes[parent as usize].right);
            let (il, ir) = (self.importance(l, p), self.importance(r, p));
            let total = il + ir;
            if total <= 0.0 || !total.is_finite() {
                return 0.0;
            }
            pdf *= if n == l { il } else { ir } / total;
            n = parent;
        }
        pdf
    }
}

/// Radians the cone test gives away to rounding.
const ANGLE_MARGIN: f32 = 2e-3;

/// Power over squared distance, times a bound on how much of the node's
/// emission can point at `p` (Conty Estevez and Kulla, eq. 3, without the
/// receiver's cosine).
pub fn importance(node: &LightNode, p: Vector3) -> f32 {
    if node.energy <= 0.0 {
        return 0.0;
    }
    let c = (node.min + node.max) * 0.5;
    let r = (node.max - node.min).length() * 0.5;
    let to_p = p - c;
    let d2 = to_p.length_sq();
    // Inside or near the bounds the distance says nothing; it is clamped to
    // the bounds' size so a point among the lights does not divide by ~0.
    let d2c = d2.max(r * r * 0.25).max(1e-12);
    let cone = &node.cone;
    if cone.theta_o + cone.theta_e >= PI {
        return node.energy / d2c;
    }
    let d = d2.sqrt();
    if d <= r {
        return node.energy / d2c;
    }
    let cos_theta = (to_p * (1.0 / d)).dot(cone.axis).clamp(-1.0, 1.0);
    let theta = cos_theta.acos();
    let theta_u = (r / d).clamp(0.0, 1.0).asin();
    // Less a margin: acos near 0 turns a rounding of the axes into ~5e-4 rad,
    // and a bound short by that would call a barely-lit point unlit.
    let theta_p = (theta - cone.theta_o - theta_u - ANGLE_MARGIN).max(0.0);
    if theta_p >= cone.theta_e {
        return 0.0;
    }
    node.energy * theta_p.cos() / d2c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(seed: u64) -> impl FnMut() -> f32 {
        let mut s = seed;
        move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    fn point_lights(n: usize, seed: u64) -> Vec<LightItem> {
        let mut r = rng(seed);
        (0..n)
            .map(|_| {
                let p = Vector3::new(r() * 20.0 - 10.0, r() * 4.0, r() * 20.0 - 10.0);
                LightItem {
                    min: p,
                    max: p,
                    energy: 0.1 + r(),
                    cone: Cone::SPHERE,
                }
            })
            .collect()
    }

    #[test]
    fn cone_union_holds_both() {
        let mut r = rng(5);
        for _ in 0..2000 {
            let dir = |r: &mut dyn FnMut() -> f32| {
                Vector3::new(r() - 0.5, r() - 0.5, r() - 0.5).normalize()
            };
            let a = Cone {
                axis: dir(&mut r),
                theta_o: r() * 1.5,
                theta_e: 0.3,
            };
            let b = Cone {
                axis: dir(&mut r),
                theta_o: r() * 1.5,
                theta_e: 0.5,
            };
            let u = a.union(b);
            for c in [a, b] {
                // The union's normal bound covers each cone's.
                let off = u.axis.dot(c.axis).clamp(-1.0, 1.0).acos();
                // acos of a dot product a rounding under 1 is ~5e-4 rad.
                assert!(off + c.theta_o <= u.theta_o + 2e-3, "{a:?} ∪ {b:?} = {u:?}");
            }
            assert!(u.theta_e >= 0.5);
        }
    }

    /// The walk's probabilities are the pdf, and sum to one over the items.
    #[test]
    fn sampling_matches_pdf() {
        let items = point_lights(37, 1);
        let tree = LightTree::build(&items);
        let p = Vector3::new(1.0, 0.5, -2.0);
        let total: f32 = (0..items.len() as u32).map(|i| tree.pdf(i, p)).sum();
        assert!((total - 1.0).abs() < 1e-4, "{total}");
        let mut counts = vec![0u32; items.len()];
        let mut r = rng(2);
        let n = 400_000;
        for _ in 0..n {
            let (i, pdf) = tree.sample(p, &mut r).unwrap();
            assert!((pdf - tree.pdf(i, p)).abs() < 1e-5 * pdf.max(1e-3));
            counts[i as usize] += 1;
        }
        for (i, &c) in counts.iter().enumerate() {
            let want = tree.pdf(i as u32, p);
            let got = c as f32 / n as f32;
            assert!(
                (got - want).abs() < 4.0 * (want / n as f32).sqrt() + 1e-4,
                "item {i}: {got} vs {want}"
            );
        }
    }

    /// Nearby lights are picked far more often than distant ones of the
    /// same power: the point of the tree.
    #[test]
    fn near_lights_dominate() {
        let mut items = point_lights(1000, 3);
        for it in &mut items {
            it.energy = 1.0;
        }
        let tree = LightTree::build(&items);
        let p = items[17].min + Vector3::new(0.05, 0.0, 0.0);
        let near = tree.pdf(17, p);
        assert!(near > 0.05, "nearest light picked with {near}");
    }

    /// A one-sided emitter facing away from a point is never picked for it;
    /// facing it, it is.
    #[test]
    fn facing_away_is_zero() {
        let up = LightItem {
            min: Vector3::new(-1.0, 2.0, -1.0),
            max: Vector3::new(1.0, 2.0, 1.0),
            energy: 1.0,
            cone: Cone::surface(Vector3::new(0.0, 1.0, 0.0)),
        };
        let down = LightItem {
            cone: Cone::surface(Vector3::new(0.0, -1.0, 0.0)),
            ..up
        };
        let tree = LightTree::build(&[up, down]);
        let below = Vector3::new(0.0, 0.0, 0.0);
        assert_eq!(tree.pdf(0, below), 0.0);
        assert!((tree.pdf(1, below) - 1.0).abs() < 1e-6);
    }
}
