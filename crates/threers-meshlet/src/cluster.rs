//! Cutting a set of triangles into meshlets.
//!
//! A meshlet is grown one triangle at a time from a seed, always taking the
//! triangle across one of its own edges that costs it least: first the ones
//! that need no new vertex (they fill a notch and shorten the outline), then
//! whichever is nearest the meshlet's centre and best aligned with its
//! average normal. Growing by nearness to the centre is what makes the
//! result round, and a round patch has the shortest boundary for its area —
//! which matters twice over here, because boundary vertices are the ones the
//! simplifier has to lock.
//!
//! When no edge-adjacent triangle is left and the meshlet still has room, it
//! takes the nearest unclaimed triangle within reach instead of closing
//! early: a mesh of many small pieces would otherwise become one meshlet per
//! piece. A last pass folds meshlets that came out small into a neighbour
//! that can hold them.

use crate::adjacency::{triangle_neighbours, NONE};
use crate::local::LocalMesh;
use crate::v3::{add, cross, dot, len, len_sq, normalize, scale, sub, P3};

/// The size a meshlet may reach, and how much its normals matter.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub max_vertices: usize,
    pub max_triangles: usize,
    /// 0 grows by distance alone; larger values prefer triangles that face
    /// the way the meshlet already does, for tighter normal cones.
    pub cone_weight: f64,
}

/// Triangle centroids in a uniform grid, for "the nearest triangle nobody
/// has claimed yet".
struct Grid {
    min: P3,
    cell: f64,
    dims: [usize; 3],
    /// Cell `c` holds `items[start[c] .. start[c] + count[c]]`. Claimed
    /// triangles are swapped out of that range as they are met.
    start: Vec<u32>,
    count: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    /// `reach` is the furthest any query will look. Cells are never made
    /// smaller than half of it: a query would only have to walk more of
    /// them to cover the same ground.
    fn new(centroids: &[P3], reach: f64) -> Self {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for c in centroids {
            for k in 0..3 {
                min[k] = min[k].min(c[k]);
                max[k] = max[k].max(c[k]);
            }
        }
        if centroids.is_empty() {
            min = [0.0; 3];
            max = [0.0; 3];
        }
        let extent = (max[0] - min[0]).max(max[1] - min[1]).max(max[2] - min[2]);
        // A surface fills its bounding box like a sheet, not like a solid:
        // about √n cells along the longest side leaves a few triangles in
        // each occupied cell.
        let res = ((centroids.len() as f64 / 8.0).sqrt().ceil() as usize).clamp(1, 128);
        let mut cell = if extent > 0.0 {
            extent / res as f64
        } else {
            1.0
        };
        if reach.is_finite() {
            cell = cell.max(0.5 * reach);
        }
        let mut dims = [1usize; 3];
        for k in 0..3 {
            dims[k] = (((max[k] - min[k]) / cell).floor() as usize + 1).clamp(1, res + 1);
        }
        let mut grid = Self {
            min,
            cell,
            dims,
            start: Vec::new(),
            count: vec![0; dims[0] * dims[1] * dims[2]],
            items: vec![0; centroids.len()],
        };
        for c in centroids {
            let i = grid.index(grid.coords(*c));
            grid.count[i] += 1;
        }
        let mut at = 0;
        grid.start = grid
            .count
            .iter()
            .map(|&n| {
                let s = at;
                at += n;
                s
            })
            .collect();
        let mut fill = grid.start.clone();
        for (t, c) in centroids.iter().enumerate() {
            let i = grid.index(grid.coords(*c));
            grid.items[fill[i] as usize] = t as u32;
            fill[i] += 1;
        }
        grid
    }

    fn coords(&self, p: P3) -> [usize; 3] {
        let mut c = [0; 3];
        for k in 0..3 {
            let f = ((p[k] - self.min[k]) / self.cell).floor();
            c[k] = if f > 0.0 {
                (f as usize).min(self.dims[k] - 1)
            } else {
                0
            };
        }
        c
    }

    fn index(&self, c: [usize; 3]) -> usize {
        (c[2] * self.dims[1] + c[1]) * self.dims[0] + c[0]
    }

    /// The unclaimed triangle whose centroid is nearest `p`, no further than
    /// `reach`, among those `accept` allows.
    ///
    /// Cells are searched in shells around `p`'s cell. Everything in shell
    /// `r + 1` or beyond is at least `r` cells away, so once the best found
    /// is nearer than that, no later shell can beat it.
    fn nearest(
        &mut self,
        p: P3,
        reach: f64,
        centroids: &[P3],
        claimed: &[u32],
        mut accept: impl FnMut(u32) -> bool,
    ) -> Option<u32> {
        let home = self.coords(p);
        let mut best: Option<(f64, u32)> = None;
        let last = self.dims[0].max(self.dims[1]).max(self.dims[2]) as i64;
        for r in 0..=last {
            let floor = (r - 1).max(0) as f64 * self.cell;
            if floor > reach || best.is_some_and(|b| b.0 <= floor * floor) {
                break;
            }
            for dz in -r..=r {
                for dy in -r..=r {
                    let on_shell = dz.abs() == r || dy.abs() == r;
                    let step = if on_shell || r == 0 { 1 } else { 2 * r };
                    let mut dx = -r;
                    while dx <= r {
                        let c = [
                            home[0] as i64 + dx,
                            home[1] as i64 + dy,
                            home[2] as i64 + dz,
                        ];
                        dx += step;
                        if (0..3).any(|k| c[k] < 0 || c[k] >= self.dims[k] as i64) {
                            continue;
                        }
                        let cell = self.index([c[0] as usize, c[1] as usize, c[2] as usize]);
                        let s = self.start[cell] as usize;
                        let mut i = 0;
                        while i < self.count[cell] as usize {
                            let t = self.items[s + i];
                            if claimed[t as usize] != NONE {
                                self.count[cell] -= 1;
                                self.items.swap(s + i, s + self.count[cell] as usize);
                                continue;
                            }
                            let d = len_sq(sub(centroids[t as usize], p));
                            let better = match best {
                                Some(b) => d < b.0 || (d == b.0 && t < b.1),
                                None => true,
                            };
                            if better && d <= reach * reach && accept(t) {
                                best = Some((d, t));
                            }
                            i += 1;
                        }
                    }
                }
            }
        }
        best.map(|b| b.1)
    }
}

/// What a frontier triangle's distance score is multiplied by when it has
/// 0, 1 or 2 unclaimed neighbours left. A triangle that nobody else can
/// reach any more is taken eagerly: left behind, it would become a scrap
/// meshlet of its own between full ones.
const HEMMED_IN: [f64; 3] = [0.1, 0.6, 1.0];

struct Builder<'a> {
    mesh: &'a LocalMesh,
    limits: Limits,
    neighbours: Vec<[u32; 3]>,
    centroid: Vec<P3>,
    normal: Vec<P3>,
    /// The meshlet each triangle is in, or [`NONE`].
    claimed: Vec<u32>,
    /// The last meshlet each wedge was added to.
    wedge_in: Vec<u32>,
    /// The last meshlet each triangle was put on the frontier of.
    frontier_of: Vec<u32>,
}

/// One meshlet while it grows.
struct Growing {
    id: u32,
    tris: Vec<u32>,
    vertices: usize,
    centroid_sum: P3,
    normal_sum: P3,
    frontier: Vec<u32>,
}

impl Builder<'_> {
    /// How many of a triangle's wedges the meshlet does not have yet.
    fn extra(&self, t: u32, id: u32) -> usize {
        let w = self.mesh.tw[t as usize];
        let mut n = 0;
        for k in 0..3 {
            // A triangle may name one wedge twice only if it is degenerate,
            // and those were dropped; three distinct lookups are enough.
            if self.wedge_in[w[k] as usize] != id {
                n += 1;
            }
        }
        n
    }

    fn add(&mut self, g: &mut Growing, t: u32) {
        self.claimed[t as usize] = g.id;
        for w in self.mesh.tw[t as usize] {
            if self.wedge_in[w as usize] != g.id {
                self.wedge_in[w as usize] = g.id;
                g.vertices += 1;
            }
        }
        g.tris.push(t);
        g.centroid_sum = add(g.centroid_sum, self.centroid[t as usize]);
        g.normal_sum = add(g.normal_sum, self.normal[t as usize]);
        for n in self.neighbours[t as usize] {
            if n != NONE && self.claimed[n as usize] == NONE && self.frontier_of[n as usize] != g.id
            {
                self.frontier_of[n as usize] = g.id;
                g.frontier.push(n);
            }
        }
    }

    /// The frontier triangle that suits the meshlet best and still fits, as
    /// an index into the frontier.
    fn best_on_frontier(&self, g: &mut Growing) -> Option<usize> {
        let claimed = &self.claimed;
        g.frontier.retain(|&t| claimed[t as usize] == NONE);
        let centre = scale(g.centroid_sum, 1.0 / g.tris.len() as f64);
        let facing = normalize(g.normal_sum);
        let room = self.limits.max_vertices - g.vertices;
        let mut best: Option<(usize, f64, usize)> = None;
        for (i, &t) in g.frontier.iter().enumerate() {
            let extra = self.extra(t, g.id);
            if extra > room {
                continue;
            }
            let spread = 1.0 - dot(self.normal[t as usize], facing);
            let open = self.neighbours[t as usize]
                .iter()
                .filter(|&&n| n != NONE && self.claimed[n as usize] == NONE)
                .count();
            let score = len_sq(sub(self.centroid[t as usize], centre))
                * (1.0 + self.limits.cone_weight * spread)
                * HEMMED_IN[open.min(2)];
            let better = match best {
                Some((e, s, _)) => extra < e || (extra == e && score < s),
                None => true,
            };
            if better {
                best = Some((extra, score, i));
            }
        }
        best.map(|b| b.2)
    }

    /// Where the next meshlet should start: on the rim of the one just
    /// finished, at the triangle most hemmed in already (fewest unclaimed
    /// neighbours — a corner that would be awkward to reach later), nearest
    /// the finished meshlet's centre among equals.
    fn seed_beside(&self, g: &Growing) -> Option<u32> {
        let centre = scale(g.centroid_sum, 1.0 / g.tris.len().max(1) as f64);
        let mut best: Option<(usize, f64, u32)> = None;
        for &t in &g.frontier {
            if self.claimed[t as usize] != NONE {
                continue;
            }
            let open = self.neighbours[t as usize]
                .iter()
                .filter(|&&n| n != NONE && self.claimed[n as usize] == NONE)
                .count();
            let d = len_sq(sub(self.centroid[t as usize], centre));
            if best.is_none_or(|b| open < b.0 || (open == b.0 && d < b.1)) {
                best = Some((open, d, t));
            }
        }
        best.map(|b| b.2)
    }
}

/// Splits the mesh's triangles into meshlets within `limits`; each inner
/// list holds triangle indices into `mesh`. `reach` is how far from a
/// meshlet's centre a triangle that is not edge-connected to it may be and
/// still be taken to fill it up.
pub(crate) fn build_clusters(mesh: &LocalMesh, limits: Limits, reach: f64) -> Vec<Vec<u32>> {
    let count = mesh.tp.len();
    let mut centroid = Vec::with_capacity(count);
    let mut normal = Vec::with_capacity(count);
    for t in 0..count {
        let [a, b, c] = mesh.corners(t);
        centroid.push(scale(add(add(a, b), c), 1.0 / 3.0));
        normal.push(normalize(cross(sub(b, a), sub(c, a))));
    }
    let mut grid = Grid::new(&centroid, reach);
    let mut b = Builder {
        mesh,
        limits,
        neighbours: triangle_neighbours(&mesh.tp),
        centroid,
        normal,
        claimed: vec![NONE; count],
        wedge_in: vec![NONE; mesh.wedges.len()],
        frontier_of: vec![NONE; count],
    };

    let mut clusters: Vec<Vec<u32>> = Vec::new();
    // Rims of finished meshlets that still had unclaimed triangles on them.
    let mut waiting: Vec<u32> = Vec::new();
    let mut waiting_at = 0;
    let mut cursor = 0;
    let mut next_seed: Option<u32> = None;
    loop {
        let seed = next_seed.take().or_else(|| {
            while waiting_at < waiting.len() {
                let t = waiting[waiting_at];
                waiting_at += 1;
                if b.claimed[t as usize] == NONE {
                    return Some(t);
                }
            }
            while cursor < count && b.claimed[cursor] != NONE {
                cursor += 1;
            }
            (cursor < count).then_some(cursor as u32)
        });
        let Some(seed) = seed else { break };
        let mut g = Growing {
            id: clusters.len() as u32,
            // The limit is the caller's and may be far more than there are
            // triangles; never reserve by it alone.
            tris: Vec::with_capacity(limits.max_triangles.min(count)),
            vertices: 0,
            centroid_sum: [0.0; 3],
            normal_sum: [0.0; 3],
            frontier: Vec::new(),
        };
        b.add(&mut g, seed);
        while g.tris.len() < limits.max_triangles {
            if let Some(i) = b.best_on_frontier(&mut g) {
                let t = g.frontier.swap_remove(i);
                b.add(&mut g, t);
                continue;
            }
            if !g.frontier.is_empty() {
                // Neighbours remain but none fits the vertex budget: full.
                break;
            }
            let centre = scale(g.centroid_sum, 1.0 / g.tris.len() as f64);
            let room = limits.max_vertices - g.vertices;
            let id = g.id;
            let found = grid.nearest(centre, reach, &b.centroid, &b.claimed, |t| {
                b.extra(t, id) <= room
            });
            match found {
                Some(t) => b.add(&mut g, t),
                None => break,
            }
        }
        next_seed = b.seed_beside(&g);
        waiting.extend(
            g.frontier
                .iter()
                .copied()
                .filter(|&t| b.claimed[t as usize] == NONE),
        );
        clusters.push(g.tris);
    }
    merge_small(&b, clusters)
}

/// Folds each meshlet that is at most half full into the neighbour it
/// shares the most edges with, when the two together are still within the
/// limits. Greedy growth leaves such scraps wherever the last free triangles
/// of a region were hemmed in by meshlets that were already full.
fn merge_small(b: &Builder<'_>, mut clusters: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
    let limits = b.limits;
    let mut owner = b.claimed.clone();
    let mut order: Vec<usize> = (0..clusters.len()).collect();
    order.sort_by_key(|&c| (clusters[c].len(), c));
    let wedges_of = |list: &[u32]| {
        let mut w: Vec<u32> = list.iter().flat_map(|&t| b.mesh.tw[t as usize]).collect();
        w.sort_unstable();
        w.dedup();
        w
    };
    for c in order {
        let size = clusters[c].len();
        if size == 0 || size * 2 > limits.max_triangles {
            continue;
        }
        // Shared edges with each neighbouring meshlet.
        let mut beside: Vec<(u32, u32)> = Vec::new();
        for &t in &clusters[c] {
            for n in b.neighbours[t as usize] {
                if n != NONE && owner[n as usize] != c as u32 {
                    let o = owner[n as usize];
                    match beside.iter_mut().find(|x| x.0 == o) {
                        Some(x) => x.1 += 1,
                        None => beside.push((o, 1)),
                    }
                }
            }
        }
        beside.sort_by_key(|x| (std::cmp::Reverse(x.1), x.0));
        let mine = wedges_of(&clusters[c]);
        for (other, _) in beside {
            let o = other as usize;
            if clusters[o].len() + size > limits.max_triangles {
                continue;
            }
            let mut all = wedges_of(&clusters[o]);
            all.extend_from_slice(&mine);
            all.sort_unstable();
            all.dedup();
            if all.len() > limits.max_vertices {
                continue;
            }
            let moved = std::mem::take(&mut clusters[c]);
            for &t in &moved {
                owner[t as usize] = other;
            }
            clusters[o].extend(moved);
            break;
        }
    }
    clusters.retain(|c| !c.is_empty());
    clusters
}

/// The total area of the mesh's triangles.
pub(crate) fn total_area(mesh: &LocalMesh) -> f64 {
    (0..mesh.tp.len())
        .map(|t| {
            let [a, b, c] = mesh.corners(t);
            0.5 * len(cross(sub(b, a), sub(c, a)))
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    fn grid_mesh(n: usize) -> LocalMesh {
        let mut positions = Vec::new();
        for j in 0..=n {
            for i in 0..=n {
                positions.push([i as f32, j as f32, 0.0]);
            }
        }
        let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
        let mut tris = Vec::new();
        for j in 0..n {
            for i in 0..n {
                tris.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                tris.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        let pos_of: Vec<u32> = (0..positions.len() as u32).collect();
        LocalMesh::new(&tris, &pos_of, &positions)
    }

    /// The limits are hard, every triangle lands in exactly one meshlet, and
    /// on a regular grid the meshlets come out nearly full: within a quarter
    /// of the fewest that the vertex limit could possibly allow.
    #[test]
    fn partitions_within_limits_and_fills_meshlets() {
        let mesh = grid_mesh(40);
        let limits = Limits {
            max_vertices: 64,
            max_triangles: 124,
            cone_weight: 0.25,
        };
        let clusters = build_clusters(&mesh, limits, 3.0);
        let mut seen = vec![0; mesh.tp.len()];
        for c in &clusters {
            assert!(!c.is_empty() && c.len() <= 124);
            let mut w: Vec<u32> = c.iter().flat_map(|&t| mesh.tw[t as usize]).collect();
            w.sort_unstable();
            w.dedup();
            assert!(w.len() <= 64);
            for &t in c {
                seen[t as usize] += 1;
            }
        }
        assert!(seen.iter().all(|&n| n == 1));
        // A block of k × k grid squares has 2k² triangles on (k + 1)²
        // vertices, so 64 vertices hold at most 98 triangles (k = 7) and
        // 3200 triangles need at least 33 meshlets.
        assert!(clusters.len() <= 33 * 5 / 4, "{} meshlets", clusters.len());
    }

    /// Scattered single triangles share no edges at all. They must still be
    /// gathered into meshlets rather than left one apiece.
    #[test]
    fn gathers_disconnected_triangles() {
        let mut rng = Rng::new(9);
        let mut positions = Vec::new();
        let mut tris = Vec::new();
        for i in 0..300u32 {
            let c = rng.in_sphere() * 10.0;
            for k in 0..3 {
                let o = rng.in_sphere() * 0.1;
                positions.push([c.x + o.x + k as f32 * 0.05, c.y + o.y, c.z + o.z]);
            }
            tris.push([3 * i, 3 * i + 1, 3 * i + 2]);
        }
        let pos_of: Vec<u32> = (0..positions.len() as u32).collect();
        let mesh = LocalMesh::new(&tris, &pos_of, &positions);
        let limits = Limits {
            max_vertices: 64,
            max_triangles: 124,
            cone_weight: 0.0,
        };
        let clusters = build_clusters(&mesh, limits, f64::INFINITY);
        // 64 vertices hold 21 separate triangles: 300 need 15 meshlets, and
        // with unlimited reach nothing forces more.
        assert_eq!(clusters.len(), 15);
        assert_eq!(clusters.iter().map(Vec::len).sum::<usize>(), 300);
    }

    /// The grid search has to return what a scan of everything would.
    #[test]
    fn grid_finds_the_nearest_unclaimed() {
        for seed_reach in [false, true] {
            nearest_matches_a_scan(seed_reach);
        }
    }

    fn nearest_matches_a_scan(seed_reach: bool) {
        let mut rng = Rng::new(21);
        let centroids: Vec<P3> = (0..500)
            .map(|_| {
                let p = rng.in_sphere() * 5.0;
                [p.x as f64, p.y as f64, 0.2 * p.z as f64]
            })
            .collect();
        let mut grid = Grid::new(&centroids, if seed_reach { 1.5 } else { f64::INFINITY });
        let mut claimed = vec![NONE; centroids.len()];
        for round in 0..400 {
            let p = rng.in_sphere() * 6.0;
            let p = [p.x as f64, p.y as f64, p.z as f64];
            let reach = if seed_reach || round % 3 == 0 {
                1.5
            } else {
                f64::INFINITY
            };
            let mut truth: Option<(f64, u32)> = None;
            for (t, c) in centroids.iter().enumerate() {
                let d = len_sq(sub(*c, p));
                if claimed[t] == NONE && d <= reach * reach && truth.is_none_or(|b| d < b.0) {
                    truth = Some((d, t as u32));
                }
            }
            let found = grid.nearest(p, reach, &centroids, &claimed, |_| true);
            assert_eq!(found, truth.map(|b| b.1));
            if let Some(t) = found {
                claimed[t as usize] = 0;
            }
        }
    }
}
