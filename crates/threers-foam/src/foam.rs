//! A Radiant Foam: the Voronoi diagram of a set of sites, each cell a
//! constant-density, constant-colour volume, and rays that walk it cell to
//! cell (Govindarajan et al., *Radiant Foam*, 2025).
//!
//! The Voronoi cells are never built as polyhedra for traversal. A ray in cell
//! `i` leaves through the bisector plane of `i` and whichever Delaunay
//! neighbour `j` it reaches first: with `n = p_j − p_i`, the plane is
//! `n·x = (|p_j|² − |p_i|²)/2`, so the exit is the smallest positive
//! `t = ((|p_j|² − |p_i|²)/2 − n·o)/(n·d)` over neighbours with `n·d > 0`.
//! Face polygons, areas and cell volumes ([`Foam::face_polygon`],
//! [`Foam::geometry`]) are built only where something needs them.

use crate::delaunay::{Delaunay, NONE};
use crate::vec::V3;

/// The Voronoi diagram of a point set, as the Delaunay graph plus what is
/// needed to recover faces.
pub struct Foam {
    /// One site per cell.
    pub sites: Vec<V3>,
    /// Neighbours of cell `i`: `adj[adj_ptr[i]..adj_ptr[i + 1]]`.
    pub adj_ptr: Vec<u32>,
    pub adj: Vec<u32>,
    /// A cell is unbounded when it lies on the hull of the sites.
    pub unbounded: Vec<bool>,
    /// Tetrahedra over cell ids; ids `>= sites.len()` are the four
    /// super-vertices.
    tets: Vec<[u32; 4]>,
    tet_nb: Vec<[u32; 4]>,
    /// For each adjacency entry, a tetrahedron holding that Delaunay edge.
    edge_tet: Vec<u32>,
    /// Circumcentre of each tetrahedron: the Voronoi vertices.
    pub corners: Vec<V3>,
    /// Voronoi vertices of cell `i`: tetrahedra `cell_corners[cell_corner_ptr[i]..cell_corner_ptr[i + 1]]`.
    pub cell_corner_ptr: Vec<u32>,
    pub cell_corners: Vec<u32>,
}

impl Foam {
    /// The foam of `points`. Points closer than the snapping grid (about a
    /// millionth of the extent) are merged; [`Foam::input_cell`] maps an
    /// input index to the cell it became.
    pub fn new(points: &[V3]) -> (Foam, Vec<u32>) {
        let d = Delaunay::new(points);
        let n = d.num_points();
        // Compact away merged points.
        let mut cell_of = vec![NONE; n];
        let mut sites = Vec::new();
        for (i, cell) in cell_of.iter_mut().enumerate() {
            if d.remap()[i] == i as u32 {
                *cell = sites.len() as u32;
                sites.push(d.vertex(i as u32));
            }
        }
        let m = sites.len() as u32;
        let map = |v: u32| {
            if (v as usize) < n {
                cell_of[v as usize]
            } else {
                m + (v - n as u32)
            }
        };
        let input_cell: Vec<u32> = (0..n).map(|i| cell_of[d.remap()[i] as usize]).collect();

        let mut slot = vec![NONE; d.tets.len()];
        let mut tets = Vec::new();
        for (t, tet) in d.live_tets() {
            slot[t] = tets.len() as u32;
            tets.push(tet.v.map(map));
        }
        let mut tet_nb = Vec::with_capacity(tets.len());
        let mut corners = Vec::with_capacity(tets.len());
        for (t, tet) in d.live_tets() {
            tet_nb.push(
                tet.n
                    .map(|x| if x == NONE { NONE } else { slot[x as usize] }),
            );
            corners.push(d.circumcenter(t));
        }

        // Delaunay edges between real cells, with one tetrahedron each.
        let mut pairs: Vec<(u32, u32, u32)> = Vec::with_capacity(tets.len() * 8);
        let mut unbounded = vec![false; sites.len()];
        for (t, v) in tets.iter().enumerate() {
            for a in 0..4 {
                for b in 0..4 {
                    if a == b {
                        continue;
                    }
                    let (va, vb) = (v[a], v[b]);
                    if va < m && vb < m {
                        pairs.push((va, vb, t as u32));
                    } else if va < m {
                        unbounded[va as usize] = true;
                    }
                }
            }
        }
        pairs.sort_unstable();
        pairs.dedup_by_key(|p| (p.0, p.1));
        let mut adj_ptr = vec![0u32; sites.len() + 1];
        for p in &pairs {
            adj_ptr[p.0 as usize + 1] += 1;
        }
        for i in 0..sites.len() {
            adj_ptr[i + 1] += adj_ptr[i];
        }
        let adj = pairs.iter().map(|p| p.1).collect();
        let edge_tet = pairs.iter().map(|p| p.2).collect();
        (
            {
                let mut cell_corner_ptr = vec![0u32; sites.len() + 1];
                for v in &tets {
                    for &c in v {
                        if c < m {
                            cell_corner_ptr[c as usize + 1] += 1;
                        }
                    }
                }
                for i in 0..sites.len() {
                    cell_corner_ptr[i + 1] += cell_corner_ptr[i];
                }
                let mut fill = cell_corner_ptr.clone();
                let mut cell_corners = vec![0u32; cell_corner_ptr[sites.len()] as usize];
                for (t, v) in tets.iter().enumerate() {
                    for &c in v {
                        if c < m {
                            cell_corners[fill[c as usize] as usize] = t as u32;
                            fill[c as usize] += 1;
                        }
                    }
                }
                Foam {
                    sites,
                    adj_ptr,
                    adj,
                    unbounded,
                    tets,
                    tet_nb,
                    edge_tet,
                    corners,
                    cell_corner_ptr,
                    cell_corners,
                }
            },
            input_cell,
        )
    }

    pub fn len(&self) -> usize {
        self.sites.len()
    }
    pub fn is_empty(&self) -> bool {
        self.sites.is_empty()
    }

    #[inline]
    pub fn neighbors(&self, i: u32) -> &[u32] {
        &self.adj[self.adj_ptr[i as usize] as usize..self.adj_ptr[i as usize + 1] as usize]
    }

    /// Index into `adj` of the edge `i → j`, if they are neighbours.
    pub fn edge_index(&self, i: u32, j: u32) -> Option<usize> {
        let s = self.adj_ptr[i as usize] as usize;
        self.neighbors(i).binary_search(&j).ok().map(|k| s + k)
    }

    /// The cell containing `x`: the nearest site, found by walking the
    /// Delaunay graph greedily from `start` (on a Delaunay graph the greedy
    /// walk always ends at the nearest site).
    pub fn locate(&self, x: V3, start: u32) -> u32 {
        let mut c = start.min(self.sites.len() as u32 - 1);
        let mut best = (self.sites[c as usize] - x).length_sq();
        loop {
            let mut next = c;
            for &j in self.neighbors(c) {
                let d = (self.sites[j as usize] - x).length_sq();
                if d < best {
                    best = d;
                    next = j;
                }
            }
            if next == c {
                return c;
            }
            c = next;
        }
    }

    /// Where a ray in cell `c` at parameter `t` leaves it: `(t_exit,
    /// next_cell)`, or `None` when the cell is open in that direction.
    #[inline]
    pub fn exit(&self, c: u32, o: V3, d: V3, t: f64) -> Option<(f64, u32)> {
        let pi = self.sites[c as usize];
        let ki = 0.5 * pi.length_sq();
        let mut best = (f64::INFINITY, NONE);
        for &j in self.neighbors(c) {
            let pj = self.sites[j as usize];
            let n = pj - pi;
            let den = n.dot(d);
            if den <= 0.0 {
                continue;
            }
            let tj = (0.5 * pj.length_sq() - ki - n.dot(o)) / den;
            if tj < best.0 {
                best = (tj, j);
            }
        }
        (best.1 != NONE).then(|| (best.0.max(t), best.1))
    }

    /// Walk a ray from `t0` to `t1`, starting in `cell` (which must contain
    /// `o + t0·d`). `visit(cell, t_in, t_out)` returns `false` to stop.
    /// Returns the cell the walk ended in.
    pub fn walk(
        &self,
        cell: u32,
        o: V3,
        d: V3,
        t0: f64,
        t1: f64,
        mut visit: impl FnMut(u32, f64, f64) -> bool,
    ) -> u32 {
        let mut c = cell;
        let mut t = t0;
        // A ray grazing a Voronoi edge can bounce between two cells with zero
        // advance; cap the steps so a degenerate case cannot hang.
        for _ in 0..1_000_000 {
            match self.exit(c, o, d, t) {
                Some((te, nc)) => {
                    let te = te.min(t1);
                    if !visit(c, t, te) || te >= t1 {
                        return c;
                    }
                    t = te;
                    c = nc;
                }
                None => {
                    visit(c, t, t1);
                    return c;
                }
            }
        }
        c
    }

    /// The Voronoi face between neighbouring cells `i` and `j`, as the ring of
    /// circumcentres of the tetrahedra around Delaunay edge `ij`, wound
    /// counter-clockwise seen from `j` (its normal points from `i` to `j`).
    /// Corners are tetrahedron indices into [`Foam::corners`].
    pub fn face_ring(&self, i: u32, j: u32, out: &mut Vec<u32>) {
        out.clear();
        let Some(e) = self.edge_index(i, j) else {
            return;
        };
        let t0 = self.edge_tet[e];
        let others = |t: u32| -> [u32; 2] {
            let mut o = [NONE; 2];
            let mut k = 0;
            for &v in &self.tets[t as usize] {
                if v != i && v != j {
                    o[k] = v;
                    k += 1;
                }
            }
            o
        };
        let mut cur = t0;
        let mut cross = others(t0)[0];
        loop {
            out.push(cur);
            let tv = self.tets[cur as usize];
            let k = tv.iter().position(|&v| v == cross).unwrap();
            let next = self.tet_nb[cur as usize][k];
            if next == NONE || next == t0 || out.len() > 4096 {
                break;
            }
            let o = others(cur);
            cross = if o[0] == cross { o[1] } else { o[0] };
            cur = next;
        }
        // Orient: the ring's normal should point along p_j − p_i.
        if out.len() >= 3 {
            let n = self.sites[j as usize] - self.sites[i as usize];
            let c0 = self.corners[out[0] as usize];
            let mut area = V3::ZERO;
            for k in 1..out.len() - 1 {
                let a = self.corners[out[k] as usize] - c0;
                let b = self.corners[out[k + 1] as usize] - c0;
                area += a.cross(b);
            }
            if area.dot(n) < 0.0 {
                out.reverse();
            }
        }
    }

    /// Face polygon between `i` and `j` in world space.
    pub fn face_polygon(&self, i: u32, j: u32) -> Vec<V3> {
        let mut ring = Vec::new();
        self.face_ring(i, j, &mut ring);
        ring.iter().map(|&t| self.corners[t as usize]).collect()
    }

    /// Whether tetrahedron `t` has a super-vertex (its circumcentre is then
    /// far outside the sites and only bounds an unbounded cell).
    pub fn corner_is_far(&self, t: u32) -> bool {
        self.tets[t as usize]
            .iter()
            .any(|&v| v as usize >= self.sites.len())
    }

    /// The Voronoi vertices of cell `i`, as tetrahedron indices into
    /// [`Foam::corners`].
    pub fn cell_corner_ids(&self, i: u32) -> &[u32] {
        &self.cell_corners[self.cell_corner_ptr[i as usize] as usize
            ..self.cell_corner_ptr[i as usize + 1] as usize]
    }

    pub fn num_corners(&self) -> usize {
        self.corners.len()
    }

    /// Face areas per adjacency entry and cell volumes (zero for unbounded
    /// cells). A cell's volume is the sum over its faces of the pyramid on
    /// the face with apex at the site, whose height is half the site
    /// distance since every face is a bisector.
    pub fn geometry(&self) -> FoamGeometry {
        let n = self.len();
        let mut face_area = vec![0.0; self.adj.len()];
        let mut volume = vec![0.0; n];
        let compute = |i: usize, areas: &mut [f64]| -> f64 {
            let mut ring = Vec::new();
            let mut vol = 0.0;
            let s = self.adj_ptr[i] as usize;
            for (k, &j) in self.neighbors(i as u32).iter().enumerate() {
                self.face_ring(i as u32, j, &mut ring);
                let a = polygon_area(ring.iter().map(|&t| self.corners[t as usize]));
                areas[k] = a;
                let h = 0.5 * (self.sites[j as usize] - self.sites[i]).length();
                vol += a * h / 3.0;
            }
            let _ = s;
            if self.unbounded[i] {
                0.0
            } else {
                vol
            }
        };
        #[cfg(feature = "parallel")]
        {
            use rayon::prelude::*;
            let mut chunks: Vec<&mut [f64]> = Vec::with_capacity(n);
            let mut rest: &mut [f64] = &mut face_area;
            for i in 0..n {
                let len = (self.adj_ptr[i + 1] - self.adj_ptr[i]) as usize;
                let (a, b) = rest.split_at_mut(len);
                chunks.push(a);
                rest = b;
            }
            volume
                .par_iter_mut()
                .zip(chunks.into_par_iter())
                .enumerate()
                .for_each(|(i, (v, a))| *v = compute(i, a));
        }
        #[cfg(not(feature = "parallel"))]
        for i in 0..n {
            let (s, e) = (self.adj_ptr[i] as usize, self.adj_ptr[i + 1] as usize);
            volume[i] = compute(i, &mut face_area[s..e]);
        }
        FoamGeometry { face_area, volume }
    }
}

/// Per-face areas (indexed like [`Foam::adj`]) and per-cell volumes.
pub struct FoamGeometry {
    pub face_area: Vec<f64>,
    pub volume: Vec<f64>,
}

/// Area of a planar polygon.
pub fn polygon_area(pts: impl Iterator<Item = V3>) -> f64 {
    let pts: Vec<V3> = pts.collect();
    if pts.len() < 3 {
        return 0.0;
    }
    let mut a = V3::ZERO;
    for k in 1..pts.len() - 1 {
        a += (pts[k] - pts[0]).cross(pts[k + 1] - pts[0]);
    }
    0.5 * a.length()
}

/// Volume rendering of a foam with one density and colour per cell:
/// `C = Σ T_k (1 − e^{−σ_k δ_k}) c_k`, `T_k = e^{−Σ_{j<k} σ_j δ_j}`.
pub fn render_ray(
    foam: &Foam,
    density: &[f32],
    color: &[[f32; 3]],
    start: u32,
    o: V3,
    d: V3,
    t_max: f64,
) -> ([f32; 3], f32) {
    let mut c = [0.0f32; 3];
    let mut tr = 1.0f64;
    foam.walk(start, o, d, 0.0, t_max, |cell, t0, t1| {
        let s = density[cell as usize] as f64;
        if s > 0.0 {
            let a = 1.0 - (-s * (t1 - t0)).exp();
            let w = (tr * a) as f32;
            let col = color[cell as usize];
            for k in 0..3 {
                c[k] += w * col[k];
            }
            tr *= 1.0 - a;
        }
        tr > 1e-4
    });
    (c, 1.0 - tr as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rand_points(n: usize, seed: u64) -> Vec<V3> {
        let mut s = seed;
        let mut r = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..n).map(|_| V3::new(r(), r(), r())).collect()
    }

    #[test]
    fn walk_visits_nearest_sites_and_covers_the_ray() {
        let pts = rand_points(2000, 3);
        let (foam, _) = Foam::new(&pts);
        let o = V3::new(0.1, 0.2, 0.15);
        let d = V3::new(0.7, 0.5, 0.4).normalize();
        let start = foam.locate(o, 0);
        let mut last = 0.0;
        let mut steps = 0;
        foam.walk(start, o, d, 0.0, 1.0, |c, t0, t1| {
            assert!((t0 - last).abs() < 1e-12, "gap in the walk");
            assert!(t1 >= t0);
            // The midpoint of each segment is nearest to that cell's site.
            let m = o + d * (0.5 * (t0 + t1));
            let near = (0..foam.len())
                .min_by(|&a, &b| {
                    (foam.sites[a] - m)
                        .length_sq()
                        .partial_cmp(&(foam.sites[b] - m).length_sq())
                        .unwrap()
                })
                .unwrap();
            if t1 - t0 > 1e-9 {
                assert_eq!(near as u32, c, "segment midpoint in the wrong cell");
            }
            last = t1;
            steps += 1;
            true
        });
        assert!((last - 1.0).abs() < 1e-12);
        assert!(steps > 5);
    }

    #[test]
    fn interior_cells_tile_the_volume() {
        // A jittered lattice plus a shell: interior cell volumes and face areas
        // agree with their totals.
        let mut pts = rand_points(3000, 11);
        for p in &mut pts {
            *p = *p * 2.0 - V3::splat(1.0);
        }
        let (foam, _) = Foam::new(&pts);
        let g = foam.geometry();
        // Sum of volumes of cells whose sites are well inside, versus the
        // volume their Voronoi regions cover estimated by sampling.
        let inner: Vec<bool> = foam
            .sites
            .iter()
            .map(|p| p.0.iter().all(|c| c.abs() < 0.6))
            .collect();
        let vsum: f64 = (0..foam.len())
            .filter(|&i| inner[i])
            .map(|i| g.volume[i])
            .sum();
        let mut hits = 0usize;
        let samples = 200_000usize;
        let mut sp = rand_points(samples, 99);
        let mut cell = 0;
        for p in &mut sp {
            *p = *p * 2.0 - V3::splat(1.0);
            cell = foam.locate(*p, cell);
            if inner[cell as usize] {
                hits += 1;
            }
        }
        let est = 8.0 * hits as f64 / samples as f64;
        assert!(
            (vsum - est).abs() / est < 0.02,
            "volume {vsum} vs sampled {est}"
        );
        // Face area is symmetric.
        for i in 0..foam.len() as u32 {
            for &j in foam.neighbors(i) {
                let a = g.face_area[foam.edge_index(i, j).unwrap()];
                let b = g.face_area[foam.edge_index(j, i).unwrap()];
                assert!((a - b).abs() <= 1e-9 * a.max(1.0));
            }
        }
    }
}
