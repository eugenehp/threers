//! A soft solid: XPBD (extended position-based dynamics, Macklin, Müller and
//! Chentanez 2016) on a tetrahedral lattice, with a detailed surface carried
//! on it.
//!
//! The lattice is cut from a regular grid: every cube whose middle is inside
//! the shape becomes six tetrahedra round its long diagonal, so neighbouring
//! cubes share faces and the body is one piece. Each step keeps the edges at
//! their length and the tetrahedra at their volume (each with a compliance:
//! 0 rigid, more softer), and can pull every node gently back toward where
//! it rests (`anchor`) — tissue tethered in place rather than a jelly that
//! wanders off.
//!
//! What acts on it: gravity; pinned nodes; a container it must stay inside
//! (a callback returning where a node that left should be); capsules pushed
//! into it (instruments: [`Capsule`]), which it flows around; a node dragged
//! by hand ([`Deformable::drag`]).
//!
//! A surface far finer than the lattice rides on it by [`Embedding`]: each
//! point is carried by the eight nodes of the cube it lies in, trilinearly,
//! so a 100 000-vertex mesh follows a few thousand nodes.
//!
//! ```
//! use threers::deformable::{Capsule, Deformable};
//! use threers::math::Vector3;
//!
//! // a 20 mm cube of soft tissue, its base fixed
//! let inside = |p: Vector3| p.x.abs() < 10.0 && p.y.abs() < 10.0 && p.z.abs() < 10.0;
//! let mut body = Deformable::from_inside(Vector3::new(-12.0, -12.0, -12.0), 4.0, [7, 7, 7], inside);
//! body.pin_where(|p| p.z < -8.0);
//! let top = Vector3::new(0.0, 0.0, 10.0);
//! let near = body.nearest(top).unwrap();
//! // a probe pressed down 4 mm into its top
//! for f in 0..60 {
//!     let tip = 13.0 - 7.0 * (f as f32 / 59.0);
//!     let probe = Capsule { a: Vector3::new(0.0, 0.0, tip), b: Vector3::new(0.0, 0.0, 40.0), radius: 2.0 };
//!     body.step(1.0 / 60.0, &[probe], None);
//! }
//! assert!(body.position(near).z < 9.0);
//! ```

use crate::math::Vector3;

/// A capsule pushed into the body: the segment `a`–`b`, `radius` round it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub a: Vector3,
    pub b: Vector3,
    pub radius: f32,
}

impl Capsule {
    /// The closest point on its axis to `p`.
    pub fn closest(&self, p: Vector3) -> Vector3 {
        let ab = self.b - self.a;
        let l2 = ab.dot(ab);
        let t = if l2 < 1e-12 {
            0.0
        } else {
            ((p - self.a).dot(ab) / l2).clamp(0.0, 1.0)
        };
        self.a + ab * t
    }
}

/// How a point rides on the lattice: the eight nodes of its cube (`u32::MAX`
/// where the cube has none) and their weights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Embedding {
    pub nodes: [u32; 8],
    pub weights: [f32; 8],
}

#[derive(Clone, Debug)]
pub struct Deformable {
    pub origin: Vector3,
    pub cell: f32,
    pub dims: [usize; 3],
    /// Grid point → node (`u32::MAX` none).
    node_at: Vec<u32>,
    rest: Vec<Vector3>,
    x: Vec<Vector3>,
    prev: Vec<Vector3>,
    v: Vec<Vector3>,
    inv_mass: Vec<f32>,
    edges: Vec<[u32; 2]>,
    edge_len: Vec<f32>,
    tets: Vec<[u32; 4]>,
    tet_vol: Vec<f32>,
    pub gravity: Vector3,
    /// Edge compliance (0 rigid; 1e-3 soft for millimetre cells).
    pub edge_compliance: f32,
    /// Volume compliance (0 incompressible).
    pub volume_compliance: f32,
    /// How hard each node is pulled back to rest, 0–1 a substep.
    pub anchor: f32,
    /// Velocity kept a second.
    pub damping: f32,
    pub substeps: usize,
    drag: Option<(u32, Vector3)>,
    /// Where the anchors pull each node, when not to rest ([`set_goals`](Self::set_goals)).
    goals: Option<Vec<Vector3>>,
}

impl Deformable {
    /// The lattice of the cubes (`dims` grid points from `origin`, `cell`
    /// apart) whose middles are `inside`.
    pub fn from_inside(
        origin: Vector3,
        cell: f32,
        dims: [usize; 3],
        inside: impl Fn(Vector3) -> bool,
    ) -> Self {
        let dims = dims.map(|d| d.max(2));
        let gi = |i: usize, j: usize, k: usize| (k * dims[1] + j) * dims[0] + i;
        let point = |i: usize, j: usize, k: usize| {
            origin + Vector3::new(i as f32, j as f32, k as f32) * cell
        };
        let mut node_at = vec![u32::MAX; dims[0] * dims[1] * dims[2]];
        let mut rest = Vec::new();
        let mut tets = Vec::new();
        for k in 0..dims[2] - 1 {
            for j in 0..dims[1] - 1 {
                for i in 0..dims[0] - 1 {
                    let mid = point(i, j, k) + Vector3::new(0.5, 0.5, 0.5) * cell;
                    if !inside(mid) {
                        continue;
                    }
                    let mut corner = [0u32; 8];
                    for (c, slot) in corner.iter_mut().enumerate() {
                        let (a, b, d) = (i + (c & 1), j + ((c >> 1) & 1), k + ((c >> 2) & 1));
                        let g = gi(a, b, d);
                        if node_at[g] == u32::MAX {
                            node_at[g] = rest.len() as u32;
                            rest.push(point(a, b, d));
                        }
                        *slot = node_at[g];
                    }
                    // six tetrahedra round the diagonal 0 → 7, one a path along the axes
                    for perm in [
                        [1, 2, 4],
                        [1, 4, 2],
                        [2, 1, 4],
                        [2, 4, 1],
                        [4, 1, 2],
                        [4, 2, 1],
                    ] {
                        let (a, b) = (perm[0], perm[0] | perm[1]);
                        tets.push([corner[0], corner[a], corner[b], corner[7]]);
                    }
                }
            }
        }
        let mut edges: Vec<[u32; 2]> = Vec::new();
        {
            let mut seen = std::collections::HashSet::new();
            for t in &tets {
                for (a, b) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
                    let e = [t[a].min(t[b]), t[a].max(t[b])];
                    if seen.insert(e) {
                        edges.push(e);
                    }
                }
            }
        }
        let edge_len = edges
            .iter()
            .map(|e| rest[e[0] as usize].distance_to(rest[e[1] as usize]))
            .collect();
        let tet_vol = tets
            .iter()
            .map(|t| {
                volume(
                    rest[t[0] as usize],
                    rest[t[1] as usize],
                    rest[t[2] as usize],
                    rest[t[3] as usize],
                )
            })
            .collect();
        let n = rest.len();
        Self {
            origin,
            cell,
            dims,
            node_at,
            x: rest.clone(),
            prev: rest.clone(),
            v: vec![Vector3::new(0.0, 0.0, 0.0); n],
            inv_mass: vec![1.0; n],
            rest,
            edges,
            edge_len,
            tets,
            tet_vol,
            gravity: Vector3::new(0.0, 0.0, 0.0),
            edge_compliance: 0.0,
            volume_compliance: 0.0,
            anchor: 0.0,
            damping: 0.2,
            substeps: 8,
            drag: None,
            goals: None,
        }
    }

    pub fn node_count(&self) -> usize {
        self.rest.len()
    }
    pub fn tet_count(&self) -> usize {
        self.tets.len()
    }
    pub fn position(&self, i: usize) -> Vector3 {
        self.x[i]
    }
    pub fn rest_position(&self, i: usize) -> Vector3 {
        self.rest[i]
    }
    pub fn positions(&self) -> &[Vector3] {
        &self.x
    }

    /// The node nearest `p`.
    pub fn nearest(&self, p: Vector3) -> Option<usize> {
        (0..self.x.len()).min_by(|&a, &b| {
            self.x[a]
                .distance_to(p)
                .total_cmp(&self.x[b].distance_to(p))
        })
    }

    /// Fixes a node where it rests.
    pub fn pin(&mut self, i: usize) {
        self.inv_mass[i] = 0.0;
        self.x[i] = self.rest[i];
        self.prev[i] = self.rest[i];
        self.v[i] = Vector3::new(0.0, 0.0, 0.0);
    }

    /// Fixes the nodes whose rest positions pass `f`; how many.
    pub fn pin_where(&mut self, f: impl Fn(Vector3) -> bool) -> usize {
        let which: Vec<usize> = (0..self.rest.len()).filter(|&i| f(self.rest[i])).collect();
        for &i in &which {
            self.pin(i);
        }
        which.len()
    }

    /// Holds node `i` at `to` until [`release`](Self::release).
    pub fn drag(&mut self, i: usize, to: Vector3) {
        self.drag = Some((i as u32, to));
    }
    pub fn release(&mut self) {
        self.drag = None;
    }

    /// Moves where the anchors pull: each node toward `goals[i]` instead of
    /// its rest position (tissue settling into a new shape — sagging, say —
    /// while its edges and volumes still keep their rest sizes). One goal a
    /// node.
    pub fn set_goals(&mut self, goals: Vec<Vector3>) {
        assert_eq!(goals.len(), self.rest.len(), "a goal a node");
        self.goals = Some(goals);
    }

    /// The anchors pull to rest again.
    pub fn clear_goals(&mut self) {
        self.goals = None;
    }

    /// Back at rest, still.
    pub fn reset(&mut self) {
        self.x = self.rest.clone();
        self.prev = self.rest.clone();
        for v in &mut self.v {
            *v = Vector3::new(0.0, 0.0, 0.0);
        }
        self.drag = None;
    }

    /// Whether any of its lattice lies within `reach` of `p` (a cheap test
    /// on the grid: the cubes round `p` that have nodes), to tell whether an
    /// instrument is anywhere near it.
    pub fn occupied_near(&self, p: Vector3, reach: f32) -> bool {
        let g = (p - self.origin) * (1.0 / self.cell);
        let r = (reach / self.cell).ceil() as i64 + 1;
        let (ci, cj, ck) = (g.x.round() as i64, g.y.round() as i64, g.z.round() as i64);
        for k in (ck - r).max(0)..=(ck + r).min(self.dims[2] as i64 - 1) {
            for j in (cj - r).max(0)..=(cj + r).min(self.dims[1] as i64 - 1) {
                for i in (ci - r).max(0)..=(ci + r).min(self.dims[0] as i64 - 1) {
                    if self.node_at
                        [(k as usize * self.dims[1] + j as usize) * self.dims[0] + i as usize]
                        != u32::MAX
                    {
                        let q =
                            self.origin + Vector3::new(i as f32, j as f32, k as f32) * self.cell;
                        if q.distance_to(p) <= reach + self.cell {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// The fastest node's speed: near zero once it has settled.
    pub fn max_speed(&self) -> f32 {
        self.v.iter().map(|v| v.length()).fold(0.0, f32::max)
    }

    /// How far it has moved: the largest node displacement from rest.
    pub fn max_displacement(&self) -> f32 {
        (0..self.x.len())
            .map(|i| self.x[i].distance_to(self.rest[i]))
            .fold(0.0, f32::max)
    }

    /// Its volume now over its volume at rest.
    pub fn volume_ratio(&self) -> f32 {
        let now: f32 = self
            .tets
            .iter()
            .map(|t| {
                volume(
                    self.x[t[0] as usize],
                    self.x[t[1] as usize],
                    self.x[t[2] as usize],
                    self.x[t[3] as usize],
                )
            })
            .sum();
        let rest: f32 = self.tet_vol.iter().sum();
        if rest.abs() < 1e-12 {
            1.0
        } else {
            now / rest
        }
    }

    /// Advances `dt` in substeps: gravity, the constraints, the capsules
    /// pushed in (`tools`), and the container (`keep_in` returns where a node
    /// outside should be).
    pub fn step(
        &mut self,
        dt: f32,
        tools: &[Capsule],
        keep_in: Option<&dyn Fn(Vector3) -> Option<Vector3>>,
    ) {
        if dt <= 0.0 || self.x.is_empty() {
            return;
        }
        let h = dt / self.substeps.max(1) as f32;
        let keep = self.damping.powf(h);
        for _ in 0..self.substeps.max(1) {
            for i in 0..self.x.len() {
                self.prev[i] = self.x[i];
                if self.inv_mass[i] == 0.0 {
                    continue;
                }
                self.v[i] = (self.v[i] + self.gravity * h) * keep;
                self.x[i] = self.x[i] + self.v[i] * h;
            }
            if let Some((i, to)) = self.drag {
                self.x[i as usize] = to;
            }
            // the instruments are rigid: their push is applied after every
            // pass, so no constraint can pull tissue back through them
            self.solve_edges(h);
            self.push_out(tools);
            self.solve_volumes(h);
            self.push_out(tools);
            // tethered to rest
            if self.anchor > 0.0 {
                for i in 0..self.x.len() {
                    if self.inv_mass[i] > 0.0 {
                        let goal = self.goals.as_ref().map_or(self.rest[i], |g| g[i]);
                        self.x[i] = self.x[i].lerp(goal, self.anchor);
                    }
                }
            }
            self.push_out(tools);
            if let Some(f) = keep_in {
                for i in 0..self.x.len() {
                    if self.inv_mass[i] > 0.0
                        && let Some(p) = f(self.x[i])
                    {
                        self.x[i] = p;
                    }
                }
            }
            if let Some((i, to)) = self.drag {
                self.x[i as usize] = to;
            }
            for i in 0..self.x.len() {
                self.v[i] = (self.x[i] - self.prev[i]) * (1.0 / h);
            }
        }
    }

    /// Every node out of every capsule (a little wider than the tool, so a
    /// node cannot slip past between lattice points), pushed back the way it
    /// came in — where it was at the substep's start — rather than along the
    /// surface: contact holds tissue instead of letting it slide off.
    fn push_out(&mut self, tools: &[Capsule]) {
        for c in tools {
            let r = c.radius + 0.25 * self.cell;
            for i in 0..self.x.len() {
                if self.inv_mass[i] == 0.0 {
                    continue;
                }
                let q = c.closest(self.x[i]);
                if (self.x[i] - q).length() >= r {
                    continue;
                }
                let back = self.prev[i] - q;
                let d = if back.length() > 1e-6 {
                    back
                } else {
                    self.x[i] - q
                };
                let n = if d.length() > 1e-6 {
                    d.normalize()
                } else {
                    (c.a - c.b).normalize()
                };
                self.x[i] = q + n * r;
            }
        }
    }

    fn solve_edges(&mut self, h: f32) {
        let alpha = self.edge_compliance / (h * h);
        for (e, &[a, b]) in self.edges.iter().enumerate() {
            let (a, b) = (a as usize, b as usize);
            let w = self.inv_mass[a] + self.inv_mass[b];
            if w == 0.0 {
                continue;
            }
            let d = self.x[a] - self.x[b];
            let l = d.length();
            if l < 1e-9 {
                continue;
            }
            let c = l - self.edge_len[e];
            let s = -c / (w + alpha);
            let n = d * (1.0 / l);
            self.x[a] = self.x[a] + n * (s * self.inv_mass[a]);
            self.x[b] = self.x[b] - n * (s * self.inv_mass[b]);
        }
    }

    fn solve_volumes(&mut self, h: f32) {
        let alpha = self.volume_compliance / (h * h);
        for (t, ids) in self.tets.iter().enumerate() {
            let [p0, p1, p2, p3] = ids.map(|i| self.x[i as usize]);
            let g1 = (p2 - p0).cross(p3 - p0) * (1.0 / 6.0);
            let g2 = (p3 - p0).cross(p1 - p0) * (1.0 / 6.0);
            let g3 = (p1 - p0).cross(p2 - p0) * (1.0 / 6.0);
            let g0 = (g1 + g2 + g3) * -1.0;
            let g = [g0, g1, g2, g3];
            let mut w = 0.0;
            for k in 0..4 {
                w += self.inv_mass[ids[k] as usize] * g[k].dot(g[k]);
            }
            if w < 1e-12 {
                continue;
            }
            let c = volume(p0, p1, p2, p3) - self.tet_vol[t];
            let s = -c / (w + alpha);
            for k in 0..4 {
                let i = ids[k] as usize;
                self.x[i] = self.x[i] + g[k] * (s * self.inv_mass[i]);
            }
        }
    }

    /// How a point (at rest) rides on the lattice.
    pub fn embed(&self, p: Vector3) -> Embedding {
        let g = (p - self.origin) * (1.0 / self.cell);
        let clamp = |x: f32, n: usize| x.floor().clamp(0.0, (n - 2) as f32) as usize;
        let (i, j, k) = (
            clamp(g.x, self.dims[0]),
            clamp(g.y, self.dims[1]),
            clamp(g.z, self.dims[2]),
        );
        let f = [
            (g.x - i as f32).clamp(0.0, 1.0),
            (g.y - j as f32).clamp(0.0, 1.0),
            (g.z - k as f32).clamp(0.0, 1.0),
        ];
        let mut e = Embedding {
            nodes: [u32::MAX; 8],
            weights: [0.0; 8],
        };
        let mut total = 0.0;
        for c in 0..8 {
            let (a, b, d) = (c & 1, (c >> 1) & 1, (c >> 2) & 1);
            let node = self.node_at[((k + d) * self.dims[1] + j + b) * self.dims[0] + i + a];
            if node == u32::MAX {
                continue;
            }
            let w = (if a == 1 { f[0] } else { 1.0 - f[0] })
                * (if b == 1 { f[1] } else { 1.0 - f[1] })
                * (if d == 1 { f[2] } else { 1.0 - f[2] });
            e.nodes[c] = node;
            e.weights[c] = w;
            total += w;
        }
        if total > 1e-6 {
            for w in &mut e.weights {
                *w /= total;
            }
            return e;
        }
        // no node at its cube's corners (a point off the lattice): the nearest node
        if let Some(n) = (0..self.rest.len()).min_by(|&a, &b| {
            self.rest[a]
                .distance_to(p)
                .total_cmp(&self.rest[b].distance_to(p))
        }) {
            e.nodes = [u32::MAX; 8];
            e.weights = [0.0; 8];
            e.nodes[0] = n as u32;
            e.weights[0] = 1.0;
        }
        e
    }

    /// How far an embedded point has moved.
    pub fn displacement(&self, e: &Embedding) -> Vector3 {
        let mut d = Vector3::new(0.0, 0.0, 0.0);
        for c in 0..8 {
            if e.nodes[c] != u32::MAX {
                let i = e.nodes[c] as usize;
                d = d + (self.x[i] - self.rest[i]) * e.weights[c];
            }
        }
        d
    }
}

/// A tetrahedron's signed volume.
fn volume(p0: Vector3, p1: Vector3, p2: Vector3, p3: Vector3) -> f32 {
    (p1 - p0).dot((p2 - p0).cross(p3 - p0)) / 6.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::new(x, y, z)
    }

    fn block() -> Deformable {
        Deformable::from_inside(v(-12.0, -12.0, -12.0), 2.0, [13, 13, 13], |p| {
            p.x.abs() < 10.0 && p.y.abs() < 10.0 && p.z.abs() < 10.0
        })
    }

    #[test]
    fn the_lattice_fills_the_shape_with_its_volume() {
        let b = block();
        assert_eq!(b.tet_count(), 10 * 10 * 10 * 6);
        assert_eq!(b.node_count(), 11 * 11 * 11);
        let vol: f32 = b.tet_vol.iter().map(|x| x.abs()).sum();
        assert!((vol - 8000.0).abs() < 1.0, "{vol}");
    }

    #[test]
    fn hung_by_its_top_it_sags_but_keeps_its_volume() {
        let mut b = block();
        b.gravity = v(0.0, 0.0, -9810.0);
        b.edge_compliance = 1e-7;
        b.pin_where(|p| p.z > 9.5);
        for _ in 0..120 {
            b.step(1.0 / 60.0, &[], None);
        }
        let low = b.positions().iter().map(|p| p.z).fold(f32::MAX, f32::min);
        assert!(low < -10.05, "no sag: {low}");
        assert!(low > -16.0, "fell apart: {low}");
        assert!(
            (b.volume_ratio() - 1.0).abs() < 0.05,
            "volume {}",
            b.volume_ratio()
        );
    }

    #[test]
    fn a_capsule_dents_it_and_the_anchors_bring_it_back() {
        let mut b = block();
        b.edge_compliance = 1e-7;
        b.anchor = 0.05;
        b.pin_where(|p| p.z < -9.5);
        // pressed down from above, to 4 mm below the top
        for f in 0..60 {
            let tip = 13.0 - 7.0 * (f as f32 / 59.0);
            let probe = Capsule {
                a: v(0.0, 0.0, tip),
                b: v(0.0, 0.0, 40.0),
                radius: 2.0,
            };
            b.step(1.0 / 60.0, &[probe], None);
        }
        // the node that was under it is pushed down ahead of the tip
        let near = (0..b.node_count())
            .find(|&i| (b.rest_position(i) - v(0.0, 0.0, 10.0)).length() < 0.1)
            .unwrap();
        assert!(b.position(near).z < 6.0, "{:?}", b.position(near));
        for _ in 0..120 {
            b.step(1.0 / 60.0, &[], None);
        }
        assert!(b.max_displacement() < 0.5, "{}", b.max_displacement());
    }

    #[test]
    fn moved_goals_draw_it_into_a_new_shape() {
        let mut b = block();
        b.edge_compliance = 1e-6;
        b.anchor = 0.05;
        // the top half settles 2 mm down, the bottom stays
        let goals = (0..b.node_count())
            .map(|i| {
                let r = b.rest_position(i);
                r - v(0.0, 0.0, 2.0 * ((r.z + 10.0) / 20.0).clamp(0.0, 1.0))
            })
            .collect();
        b.set_goals(goals);
        for _ in 0..120 {
            b.step(1.0 / 60.0, &[], None);
        }
        let top = b.nearest(v(0.0, 0.0, 8.0)).unwrap();
        let moved = b.rest_position(top).z - b.position(top).z;
        assert!(moved > 1.0 && moved < 2.5, "{moved}");
        b.clear_goals();
        for _ in 0..120 {
            b.step(1.0 / 60.0, &[], None);
        }
        assert!(b.max_displacement() < 0.3);
    }

    #[test]
    fn it_knows_what_is_near_it_and_when_it_has_settled() {
        let mut b = block();
        assert!(b.occupied_near(v(0.0, 0.0, 12.0), 3.0));
        assert!(!b.occupied_near(v(0.0, 0.0, 40.0), 3.0));
        b.pin_where(|p| p.z < -9.5);
        let corner = b.nearest(v(10.0, 10.0, 10.0)).unwrap();
        b.drag(corner, v(13.0, 13.0, 12.0));
        b.step(1.0 / 60.0, &[], None);
        b.release();
        assert!(b.max_speed() > 1.0);
        b.anchor = 0.1;
        for _ in 0..300 {
            b.step(1.0 / 60.0, &[], None);
        }
        assert!(b.max_speed() < 0.5, "{}", b.max_speed());
    }

    #[test]
    fn a_surface_rides_on_the_lattice() {
        let mut b = block();
        b.pin_where(|p| p.z < -9.5);
        let p = v(1.3, -2.7, 9.0);
        let e = b.embed(p);
        assert!(b.displacement(&e).length() < 1e-6);
        // drag a corner of its top: the point near it follows, a far one less
        let corner = b.nearest(v(10.0, 10.0, 10.0)).unwrap();
        for _ in 0..30 {
            b.drag(corner, v(14.0, 14.0, 12.0));
            b.step(1.0 / 60.0, &[], None);
        }
        let near = b.displacement(&b.embed(v(9.0, 9.0, 9.0)));
        let far = b.displacement(&b.embed(v(-9.0, -9.0, 9.0)));
        assert!(
            near.length() > 1.0 && near.length() > 2.0 * far.length(),
            "{near:?} {far:?}"
        );
    }
}
