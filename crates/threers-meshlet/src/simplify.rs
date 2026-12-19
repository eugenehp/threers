//! Simplifying one group of meshlets without disturbing its rim.
//!
//! The method is quadric edge collapse (Garland and Heckbert, 1997) with the
//! vertex kept at one end of the edge: a collapse `p → q` deletes `p`, moves
//! every triangle that used it onto `q`, and drops the one or two triangles
//! that had both. Because the surviving vertex is always one the source mesh
//! had, no new vertices are ever made, nothing has to be interpolated, and
//! every level of detail indexes the caller's own vertex buffer.
//!
//! What a hierarchy of meshlets needs from the simplifier is not a small
//! error — that is measured afterwards, in `deviation` — but three
//! guarantees about what it will not do:
//!
//! * **Locked vertices never move.** The caller locks every position that a
//!   triangle outside the group also uses. The group's rim is then identical
//!   before and after, so whichever version of the group is drawn, it meets
//!   its neighbours edge for edge. A locked vertex can still be the `q` of a
//!   collapse: things may merge *onto* the rim.
//! * **The topology stays what it was.** A collapse is made only when the
//!   *link condition* holds: the two ends have no neighbours in common other
//!   than the vertices opposite their shared edge, and those two are not
//!   themselves joined on both sides. Without it a collapse can
//!   glue two sheets together along an edge with four triangles, and nothing
//!   downstream would notice until a crack test did. On the open boundary
//!   the same condition, extended to it, says a boundary vertex may only
//!   slide along the boundary.
//! * **No new edge joins two locked vertices.** The link condition can only
//!   see this group. Two vertices on the rim are also in some other group,
//!   which might hold an edge between them already; so no group ever adds
//!   one, and across the whole hierarchy an edge never gets a third
//!   triangle.
//! * **No triangle turns over or loses its area.**
//!
//! Vertices that were not locked and yet are not ordinary — on an edge with
//! three or more triangles, or where two fans touch at a point — are locked
//! here, since none of the reasoning above applies to them.

use crate::adjacency::{for_each_edge, sorted_sides};
use crate::quadric::Quadric;
use crate::v3::{cross, dot, len, len_sq, normalize, sub, P3};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// Weight of the plane that holds an open boundary edge in place, as a
/// multiple of the edge's squared length — about the weight of two faces
/// that size. An open edge has only one face pulling on it; without help
/// its vertices drift inwards and the outline shrinks. Much more than this
/// and the outline keeps its vertices so long that the surface behind it is
/// stripped instead: at 4, the coarse levels of an open tube were mostly
/// two rings of vertices with almost nothing between them.
const BORDER_WEIGHT: f64 = 1.0;
/// The same for an edge where the attributes are discontinuous (a texture
/// seam, a hard crease given as split vertices), so the seam keeps its shape.
const SEAM_WEIGHT: f64 = 1.0;
/// On a flat region every quadric error is zero and the order of collapses
/// would be left to rounding. This small multiple of the edge's squared
/// length breaks the tie in favour of short edges, which keeps the triangles
/// of a flat region evenly sized instead of fanning from one corner.
const LENGTH_TIEBREAK: f64 = 1e-7;
/// A collapse is refused when it would turn a triangle's normal by more than
/// about 78° — the cosine below this.
const MAX_TURN_COS: f64 = 0.2;

/// A collapse waiting to be tried.
struct Candidate {
    cost: f64,
    from: u32,
    to: u32,
    /// The versions of both ends when the cost was computed; a candidate
    /// whose ends have changed since is stale and is thrown away.
    from_version: u32,
    to_version: u32,
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Candidate {}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Candidate {
    /// Cheapest first out of a max-heap, with the vertex ids as a tiebreak so
    /// that the order never depends on how the heap happened to be filled.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.from.cmp(&self.from))
            .then_with(|| other.to.cmp(&self.to))
    }
}

struct Mesh<'a> {
    pos: &'a [P3],
    /// Triangles by position id and by wedge, corner for corner.
    tp: Vec<[u32; 3]>,
    tw: Vec<[u32; 3]>,
    alive: Vec<bool>,
    live: usize,
    /// Triangles around each position. May list dead ones; readers skip them.
    around: Vec<Vec<u32>>,
    quadric: Vec<Quadric>,
    locked: Vec<bool>,
    /// On an edge with a single triangle.
    border: Vec<bool>,
    version: Vec<u32>,
    /// Scratch marks, valid when equal to the current `stamp`.
    mark: Vec<u32>,
    stamp: u32,
    heap: BinaryHeap<Candidate>,
}

/// What is left of the group: its triangles by wedge and by position id.
pub(crate) struct Simplified {
    pub wedges: Vec<[u32; 3]>,
    pub positions: Vec<[u32; 3]>,
}

/// Collapses edges, cheapest first, until at most `target` triangles are left
/// or no collapse that keeps the guarantees above remains.
///
/// `tp` and `tw` are the same triangles by position id and by wedge; `pos`
/// and `locked` are indexed by position id.
pub(crate) fn simplify(
    pos: &[P3],
    tp: &[[u32; 3]],
    tw: &[[u32; 3]],
    locked: &[bool],
    target: usize,
) -> Simplified {
    let mut mesh = Mesh::new(pos, tp, tw, locked);
    mesh.push_all();
    let mut progress = false;
    loop {
        while mesh.live > target {
            let Some(c) = mesh.heap.pop() else { break };
            if mesh.version[c.from as usize] != c.from_version
                || mesh.version[c.to as usize] != c.to_version
            {
                continue;
            }
            if mesh.try_collapse(c.from, c.to) {
                progress = true;
                mesh.push_around(c.to);
            }
        }
        // A collapse refused earlier can become legal once its surroundings
        // have changed, and only the edges at the surviving vertex are
        // re-queued after each collapse. So when the queue runs dry short of
        // the target, queue everything again — until a whole pass changes
        // nothing.
        if mesh.live <= target || !progress {
            break;
        }
        progress = false;
        mesh.push_all();
    }
    let mut out = Simplified {
        wedges: Vec::with_capacity(mesh.live),
        positions: Vec::with_capacity(mesh.live),
    };
    for t in 0..mesh.tp.len() {
        if mesh.alive[t] {
            out.wedges.push(mesh.tw[t]);
            out.positions.push(mesh.tp[t]);
        }
    }
    out
}

impl<'a> Mesh<'a> {
    fn new(pos: &'a [P3], tp: &[[u32; 3]], tw: &[[u32; 3]], locked: &[bool]) -> Self {
        let n = pos.len();
        let mut mesh = Self {
            pos,
            tp: tp.to_vec(),
            tw: tw.to_vec(),
            alive: vec![true; tp.len()],
            live: tp.len(),
            around: vec![Vec::new(); n],
            quadric: vec![Quadric::default(); n],
            locked: locked.to_vec(),
            border: vec![false; n],
            version: vec![0; n],
            mark: vec![0; n],
            stamp: 0,
            heap: BinaryHeap::new(),
        };
        for (t, tri) in tp.iter().enumerate() {
            for &v in tri {
                mesh.around[v as usize].push(t as u32);
            }
            // Each face pulls its corners towards its plane, by its area.
            let [a, b, c] = [
                pos[tri[0] as usize],
                pos[tri[1] as usize],
                pos[tri[2] as usize],
            ];
            let n = cross(sub(b, a), sub(c, a));
            let area = 0.5 * len(n);
            if area > 0.0 {
                let q = Quadric::plane(normalize(n), a, area);
                for &v in tri {
                    mesh.quadric[v as usize].add(&q);
                }
            }
        }
        mesh.classify_edges();
        for v in 0..n {
            if !mesh.locked[v] && !mesh.is_single_fan(v as u32) {
                mesh.locked[v] = true;
            }
        }
        mesh
    }

    /// Finds the open, seam and overcrowded edges and gives each its due:
    /// a holding plane for the first two, a lock for the third.
    fn classify_edges(&mut self) {
        let sorted = sorted_sides(&self.tp, |i| i as u32);
        // Open edges, then seam edges: (end, end, a triangle on it, weight).
        let mut holds: Vec<(u32, u32, u32, f64)> = Vec::new();
        let mut seams: Vec<(u32, u32, u32, f64)> = Vec::new();
        let mut crowded: Vec<u64> = Vec::new();
        for_each_edge(&sorted, |key, run| {
            let (a, b) = ((key >> 32) as u32, (key & 0xffff_ffff) as u32);
            match run.len() {
                1 => holds.push((a, b, run[0].1, BORDER_WEIGHT)),
                2 => {
                    let (t0, t1) = (run[0].1 as usize, run[1].1 as usize);
                    let wedge = |t: usize, v: u32| {
                        let k = self.tp[t].iter().position(|&x| x == v).unwrap_or(0);
                        self.tw[t][k]
                    };
                    if wedge(t0, a) != wedge(t1, a) || wedge(t0, b) != wedge(t1, b) {
                        seams.push((a, b, run[0].1, SEAM_WEIGHT));
                        seams.push((a, b, run[1].1, SEAM_WEIGHT));
                    }
                }
                _ => crowded.push(key),
            }
        });
        for key in crowded {
            self.locked[(key >> 32) as usize] = true;
            self.locked[(key & 0xffff_ffff) as usize] = true;
        }
        let open = holds.len();
        holds.extend(seams);
        for (i, &(a, b, _, _)) in holds.iter().enumerate() {
            if i < open {
                self.border[a as usize] = true;
                self.border[b as usize] = true;
            }
        }
        for (a, b, t, weight) in holds {
            // The plane through the edge, square to the triangle: distance
            // from it is how far a point has strayed sideways off the edge's
            // line while staying in the surface.
            let tri = self.tp[t as usize];
            let [p0, p1, p2] = [
                self.pos[tri[0] as usize],
                self.pos[tri[1] as usize],
                self.pos[tri[2] as usize],
            ];
            let face = cross(sub(p1, p0), sub(p2, p0));
            let (pa, pb) = (self.pos[a as usize], self.pos[b as usize]);
            let edge = sub(pb, pa);
            let side = cross(edge, face);
            if len_sq(side) > 0.0 {
                let q = Quadric::plane(normalize(side), pa, weight * len_sq(edge));
                self.quadric[a as usize].add(&q);
                self.quadric[b as usize].add(&q);
            }
        }
    }

    /// Whether the triangles around `v` form one fan: a closed ring, or a
    /// single open wedge that starts and ends on the boundary. Anything else
    /// (two fans meeting at a point, a fan that revisits a neighbour) is a
    /// vertex the link condition was not written for.
    fn is_single_fan(&self, v: u32) -> bool {
        let tris = &self.around[v as usize];
        if tris.is_empty() {
            return false;
        }
        // The spokes: every neighbour of v, with how many of v's triangles
        // use it. An inner spoke has two, a boundary spoke one.
        let mut spokes: Vec<(u32, u32)> = Vec::with_capacity(tris.len() + 1);
        for &t in tris {
            for &x in &self.tp[t as usize] {
                if x != v {
                    match spokes.iter_mut().find(|s| s.0 == x) {
                        Some(s) => s.1 += 1,
                        None => spokes.push((x, 1)),
                    }
                }
            }
        }
        let ends = spokes.iter().filter(|s| s.1 == 1).count();
        if spokes.iter().any(|s| s.1 > 2) || (ends != 0 && ends != 2) {
            return false;
        }
        // One fan and not several: walking from triangle to triangle across
        // shared spokes has to reach them all.
        let mut reached = vec![false; tris.len()];
        let mut todo = vec![0usize];
        reached[0] = true;
        let mut count = 1;
        while let Some(i) = todo.pop() {
            let a = self.tp[tris[i] as usize];
            for (j, &t) in tris.iter().enumerate() {
                if !reached[j] && self.tp[t as usize].iter().any(|x| *x != v && a.contains(x)) {
                    reached[j] = true;
                    count += 1;
                    todo.push(j);
                }
            }
        }
        count == tris.len()
    }

    /// What collapsing `from` onto `to` would cost: the mean squared
    /// distance, weighted by area, from where the merged vertex ends up to
    /// every plane either end has stood for so far.
    ///
    /// The mean and not the sum. A sum discounts small triangles — the tip
    /// of a spike, the cap at a sphere's pole — by their small area, and
    /// flattens them first; but the error a group is charged with is its
    /// worst distance, wherever that is, and one flattened tip is charged to
    /// every meshlet of the group.
    fn cost(&self, from: u32, to: u32) -> f64 {
        let mut q = self.quadric[from as usize];
        q.add(&self.quadric[to as usize]);
        let (a, b) = (self.pos[from as usize], self.pos[to as usize]);
        let mean = if q.w > 0.0 { q.eval(b) / q.w } else { 0.0 };
        mean + LENGTH_TIEBREAK * len_sq(sub(a, b))
    }

    fn push(&mut self, from: u32, to: u32) {
        if self.locked[from as usize] {
            return;
        }
        let cost = self.cost(from, to);
        self.heap.push(Candidate {
            cost,
            from,
            to,
            from_version: self.version[from as usize],
            to_version: self.version[to as usize],
        });
    }

    fn push_all(&mut self) {
        self.heap.clear();
        for t in 0..self.tp.len() {
            if self.alive[t] {
                let tri = self.tp[t];
                for k in 0..3 {
                    let (a, b) = (tri[k], tri[(k + 1) % 3]);
                    // An inner edge is met again, the other way round, from
                    // the triangle across it; pushing from the lower id only
                    // would miss boundary edges, so both ways from here and
                    // let the duplicates be discarded when they are popped.
                    self.push(a, b);
                    self.push(b, a);
                }
            }
        }
    }

    /// Queues every edge at `v`, both ways, after `v` has changed.
    fn push_around(&mut self, v: u32) {
        self.stamp += 1;
        let stamp = self.stamp;
        for i in 0..self.around[v as usize].len() {
            let t = self.around[v as usize][i] as usize;
            if !self.alive[t] {
                continue;
            }
            for x in self.tp[t] {
                if x != v && self.mark[x as usize] != stamp {
                    self.mark[x as usize] = stamp;
                    self.push(v, x);
                    self.push(x, v);
                }
            }
        }
    }

    /// Collapses `from` onto `to` if every guarantee in the module's
    /// documentation survives it. Returns whether it did.
    fn try_collapse(&mut self, from: u32, to: u32) -> bool {
        let (p, q) = (from as usize, to as usize);
        if self.locked[p] {
            return false;
        }
        let alive = &self.alive;
        self.around[p].retain(|&t| alive[t as usize]);
        self.around[q].retain(|&t| alive[t as usize]);
        let fan = self.around[p].clone();
        // A boundary vertex with a single triangle is a corner of the
        // outline. Collapsing it would delete the triangle outright, and a
        // small open patch could be whittled away to nothing that way.
        if fan.len() < 2 {
            return false;
        }
        let shared: Vec<u32> = fan
            .iter()
            .copied()
            .filter(|&t| self.tp[t as usize].contains(&to))
            .collect();
        // An inner vertex's edges have two triangles each. A boundary vertex
        // may only move along the boundary, whose edges have one.
        let expect = if self.border[p] { 1 } else { 2 };
        if shared.len() != expect {
            return false;
        }

        // The link condition: the neighbours the two ends have in common
        // must be exactly the vertices opposite the shared edge, of which
        // there is one per shared triangle.
        self.stamp += 2;
        let (near_p, counted) = (self.stamp - 1, self.stamp);
        for &t in &fan {
            for x in self.tp[t as usize] {
                if x != from {
                    self.mark[x as usize] = near_p;
                }
            }
        }
        let mut common = 0;
        for &t in &self.around[q] {
            for x in self.tp[t as usize] {
                if x != to && x != from && self.mark[x as usize] == near_p {
                    self.mark[x as usize] = counted;
                    common += 1;
                }
            }
        }
        if common != expect {
            return false;
        }
        // Nor may the collapse join two locked vertices that were not joined
        // before. Both are on the group's rim, which another group shares,
        // and that group cannot be seen from here: it may already have an
        // edge between the same two (a chord across a bend in the rim), or
        // be about to make one, and then four triangles would meet there.
        // If no group ever adds an edge between two rim vertices, no edge
        // can come to exist twice.
        if self.locked[q] {
            for &t in &fan {
                for x in self.tp[t as usize] {
                    if x != from
                        && x != to
                        && self.mark[x as usize] == near_p
                        && self.locked[x as usize]
                    {
                        return false;
                    }
                }
            }
        }
        // The same condition for edges: the two opposite vertices must not
        // be joined to each other in both fans. If triangles (from, x, y)
        // and (to, x, y) both exist, the collapse lays one on top of the
        // other — this is what stops a tetrahedron folding flat.
        if shared.len() == 2 {
            let opposite = |t: u32| {
                let tri = self.tp[t as usize];
                tri.into_iter()
                    .find(|&x| x != from && x != to)
                    .unwrap_or(from)
            };
            let (x, y) = (opposite(shared[0]), opposite(shared[1]));
            let joins = |list: &[u32]| {
                list.iter()
                    .any(|&t| self.tp[t as usize].contains(&x) && self.tp[t as usize].contains(&y))
            };
            if joins(&fan) && joins(&self.around[q]) {
                return false;
            }
        }

        // Every triangle that moves needs a wedge at `to` to move onto, and
        // it has to be the wedge on its own side of any seam: the one that a
        // shared triangle pairs with this triangle's wedge at `from`. If
        // there is none, `from` sits on a seam that does not run along this
        // edge, and the collapse would drag the seam sideways.
        let corner = |tri: [u32; 3], v: u32| tri.iter().position(|&x| x == v).unwrap_or(0);
        let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(2);
        for &t in &shared {
            let tri = self.tp[t as usize];
            let pair = (
                self.tw[t as usize][corner(tri, from)],
                self.tw[t as usize][corner(tri, to)],
            );
            match pairs.iter().find(|x| x.0 == pair.0) {
                Some(existing) if existing.1 != pair.1 => return false,
                Some(_) => {}
                None => pairs.push(pair),
            }
        }
        let mut moves: Vec<(u32, usize, u32)> = Vec::with_capacity(fan.len());
        for &t in &fan {
            if shared.contains(&t) {
                continue;
            }
            let tri = self.tp[t as usize];
            let k = corner(tri, from);
            let Some(pair) = pairs.iter().find(|x| x.0 == self.tw[t as usize][k]) else {
                return false;
            };
            // The triangle before and after, to see that it neither turns
            // over nor collapses to a line.
            let mut before = [
                self.pos[tri[0] as usize],
                self.pos[tri[1] as usize],
                self.pos[tri[2] as usize],
            ];
            let n0 = cross(sub(before[1], before[0]), sub(before[2], before[0]));
            before[k] = self.pos[q];
            let after = before;
            let n1 = cross(sub(after[1], after[0]), sub(after[2], after[0]));
            let longest = len_sq(sub(after[1], after[0]))
                .max(len_sq(sub(after[2], after[1])))
                .max(len_sq(sub(after[0], after[2])));
            // |n1| is twice the area; against the longest side squared it is
            // the triangle's thinness, and 1e-10 of that is a sliver.
            if len_sq(n1) <= 1e-20 * longest * longest {
                return false;
            }
            if len_sq(n0) > 0.0 && dot(n0, n1) <= MAX_TURN_COS * len(n0) * len(n1) {
                return false;
            }
            moves.push((t, k, pair.1));
        }

        for &t in &shared {
            self.alive[t as usize] = false;
            self.live -= 1;
        }
        for (t, k, wedge) in moves {
            self.tp[t as usize][k] = to;
            self.tw[t as usize][k] = wedge;
            self.around[q].push(t);
        }
        let alive = &self.alive;
        self.around[q].retain(|&t| alive[t as usize]);
        self.around[p].clear();
        let moved = self.quadric[p];
        self.quadric[q].add(&moved);
        self.version[p] += 1;
        self.version[q] += 1;
        true
    }
}

#[cfg(test)]
#[path = "simplify_tests.rs"]
mod tests;
