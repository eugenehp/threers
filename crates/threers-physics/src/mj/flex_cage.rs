//! Shell cages (MuJoCo's `flex_interp < 0`): an interpolated flex with
//! `elastic2d` is carried by the boundary nodes of its box alone, the
//! box's surface shrink-wrapped onto the mesh (`ShrinkWrapCage`), its
//! quads split along their shorter diagonals into the cage's triangles
//! (`TriangulateCage`, `mj_flexCageTopo`), and every vertex of the mesh
//! bound to four cage nodes (`BindVerticesToCage`). The cage's triangles
//! stretch and bend as a cloth's do.

use super::math::*;

/// A shell cage: the quads' diagonals (`flex_cagediag`), the topology
/// they give (`mj_flexCageTopo`: triangles, their edges, the edges'
/// nodes and opposite nodes), the edges' rest lengths
/// (`mj_flexCageEdgeLen0`), and each vertex's four nodes and weights
/// (`flex_vertnode`, `flex_vertweight`).
#[derive(Debug, Clone, Default)]
pub struct Cage {
    pub diag: Vec<bool>,
    pub elem: Vec<usize>,
    pub elemedge: Vec<usize>,
    pub edges: Vec<[usize; 2]>,
    pub flaps: Vec<[i64; 2]>,
    pub len0: Vec<f64>,
    pub vertnode: Vec<[usize; 4]>,
    pub vertweight: Vec<[f64; 4]>,
}

/// `ClosestPointOnTriangle`: the point of triangle (a, b, c) closest to
/// `p` (Ericson, Real-Time Collision Detection 5.1.5).
fn closest_point_on_triangle(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let denom = d1 - d3;
        let v = if denom > 0.0 { d1 / denom } else { 0.0 };
        return [a[0] + v * ab[0], a[1] + v * ab[1], a[2] + v * ab[2]];
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let denom = d2 - d6;
        let w = if denom > 0.0 { d2 / denom } else { 0.0 };
        return [a[0] + w * ac[0], a[1] + w * ac[1], a[2] + w * ac[2]];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let denom = (d4 - d3) + (d5 - d6);
        let w = if denom > 0.0 { (d4 - d3) / denom } else { 0.0 };
        return [
            b[0] + w * (c[0] - b[0]),
            b[1] + w * (c[1] - b[1]),
            b[2] + w * (c[2] - b[2]),
        ];
    }
    let sum = va + vb + vc;
    if sum <= 0.0 {
        return a;
    }
    let denom = 1.0 / sum;
    let v = vb * denom;
    let w = vc * denom;
    [
        a[0] + v * ab[0] + w * ac[0],
        a[1] + v * ab[1] + w * ac[1],
        a[2] + v * ab[2] + w * ac[2],
    ]
}

struct BvhNode {
    bmin: V3,
    bmax: V3,
    left: usize,
    right: usize,
    start: usize,
    count: usize,
}

/// `ShellTriBVH`: a median-split hierarchy of triangles for closest-point
/// queries.
struct TriBvh<'a> {
    verts: &'a [V3],
    tris: &'a [usize],
    order: Vec<usize>,
    nodes: Vec<BvhNode>,
}

impl<'a> TriBvh<'a> {
    /// `Build`: triangles whose doubled area is not above `min_area2`
    /// are left out (all kept when none passes).
    fn build(verts: &'a [V3], tris: &'a [usize], min_area2: f64) -> Self {
        let ntri = tris.len() / 3;
        let mut order = Vec::with_capacity(ntri);
        if min_area2 > 0.0 {
            let min_n2 = min_area2 * min_area2;
            for i in 0..ntri {
                let (p0, p1, p2) = (
                    verts[tris[3 * i]],
                    verts[tris[3 * i + 1]],
                    verts[tris[3 * i + 2]],
                );
                let nrm = cross(sub(p1, p0), sub(p2, p0));
                if dot(nrm, nrm) > min_n2 {
                    order.push(i);
                }
            }
        }
        if order.is_empty() {
            order = (0..ntri).collect();
        }
        let mut bvh = TriBvh {
            verts,
            tris,
            order,
            nodes: Vec::new(),
        };
        let nkeep = bvh.order.len();
        if nkeep > 0 {
            bvh.build_rec(0, nkeep);
        }
        bvh
    }

    fn build_rec(&mut self, start: usize, count: usize) -> usize {
        let id = self.nodes.len();
        let (mut bmin, mut bmax) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for i in start..start + count {
            let t = self.order[i];
            for k in 0..3 {
                let p = self.verts[self.tris[3 * t + k]];
                for a in 0..3 {
                    bmin[a] = f64::min(bmin[a], p[a]);
                    bmax[a] = f64::max(bmax[a], p[a]);
                }
            }
        }
        self.nodes.push(BvhNode {
            bmin,
            bmax,
            left: 0,
            right: 0,
            start: 0,
            count: 0,
        });
        if count <= 8 {
            self.nodes[id].start = start;
            self.nodes[id].count = count;
            return id;
        }
        let mut axis = 0;
        let (ext0, ext1, ext2) = (bmax[0] - bmin[0], bmax[1] - bmin[1], bmax[2] - bmin[2]);
        if ext1 > ext0 && ext1 >= ext2 {
            axis = 1;
        } else if ext2 > ext0 && ext2 > ext1 {
            axis = 2;
        }
        let mid = start + count / 2;
        // (std::nth_element about the median by centroid, ties by index:
        // the order is total, so each half holds the same triangles as
        // here, sorted; only the order inside a leaf can differ.)
        let (verts, tris) = (self.verts, self.tris);
        let key = |t: usize| {
            verts[tris[3 * t]][axis] + verts[tris[3 * t + 1]][axis] + verts[tris[3 * t + 2]][axis]
        };
        self.order[start..start + count].sort_by(|&a, &b| {
            let (ca, cb) = (key(a), key(b));
            if ca != cb {
                ca.partial_cmp(&cb).unwrap()
            } else {
                a.cmp(&b)
            }
        });
        let left = self.build_rec(start, mid - start);
        let right = self.build_rec(mid, start + count - mid);
        self.nodes[id].left = left;
        self.nodes[id].right = right;
        id
    }

    fn box_dist2(p: V3, bmin: &V3, bmax: &V3) -> f64 {
        let mut d2 = 0.0;
        for a in 0..3 {
            if p[a] < bmin[a] {
                let d = bmin[a] - p[a];
                d2 += d * d;
            } else if p[a] > bmax[a] {
                let d = p[a] - bmax[a];
                d2 += d * d;
            }
        }
        d2
    }

    /// `ClosestPoint`: the distance, the closest point and its triangle
    /// (-1 without triangles); among points equally close (within
    /// `1e-12`) the lexicographically smallest, then the lowest triangle.
    fn closest_point(&self, p: V3) -> (f64, V3, i64) {
        let mut best_d2 = f64::INFINITY;
        let mut best_tri = 0usize;
        let mut out = [0.0; 3];
        if self.nodes.is_empty() {
            return (best_d2, out, -1);
        }
        let lex_less = |a: &V3, b: &V3| {
            for k in 0..3 {
                if (a[k] - b[k]).abs() > 1e-12 {
                    return a[k] < b[k];
                }
            }
            false
        };
        let mut stack = [0usize; 64];
        let mut sp = 0;
        stack[sp] = 0;
        sp += 1;
        while sp > 0 {
            sp -= 1;
            let nd = &self.nodes[stack[sp]];
            let mut eps = if best_d2.is_finite() {
                1e-12 * best_d2 + 1e-24
            } else {
                0.0
            };
            if Self::box_dist2(p, &nd.bmin, &nd.bmax) > best_d2 + eps {
                continue;
            }
            if nd.count > 0 {
                for i in nd.start..nd.start + nd.count {
                    let ti = self.order[i];
                    let q = closest_point_on_triangle(
                        p,
                        self.verts[self.tris[3 * ti]],
                        self.verts[self.tris[3 * ti + 1]],
                        self.verts[self.tris[3 * ti + 2]],
                    );
                    let (dx, dy, dz) = (p[0] - q[0], p[1] - q[1], p[2] - q[2]);
                    let d2 = dx * dx + dy * dy + dz * dz;
                    eps = if best_d2.is_finite() {
                        1e-12 * best_d2 + 1e-24
                    } else {
                        0.0
                    };
                    if d2 < best_d2 - eps {
                        best_d2 = d2;
                        best_tri = ti;
                        out = q;
                    } else if d2 <= best_d2 + eps {
                        if lex_less(&q, &out) || (!lex_less(&out, &q) && ti < best_tri) {
                            best_tri = ti;
                            out = q;
                        }
                        if d2 < best_d2 {
                            best_d2 = d2;
                        }
                    }
                }
            } else {
                let (l, r) = (&self.nodes[nd.left], &self.nodes[nd.right]);
                let dl = Self::box_dist2(p, &l.bmin, &l.bmax);
                let dr = Self::box_dist2(p, &r.bmin, &r.bmax);
                if dl < dr {
                    if dr <= best_d2 + eps && sp < 64 {
                        stack[sp] = nd.right;
                        sp += 1;
                    }
                    if dl <= best_d2 + eps && sp < 64 {
                        stack[sp] = nd.left;
                        sp += 1;
                    }
                } else {
                    if dl <= best_d2 + eps && sp < 64 {
                        stack[sp] = nd.left;
                        sp += 1;
                    }
                    if dr <= best_d2 + eps && sp < 64 {
                        stack[sp] = nd.right;
                        sp += 1;
                    }
                }
            }
        }
        (best_d2.sqrt(), out, best_tri as i64)
    }
}

/// `BoxSurfaceNodeCount`: the boundary nodes of an (nx, ny, nz) grid.
pub fn box_surface_node_count(nx: usize, ny: usize, nz: usize) -> usize {
    let (ex, ey, ez) = (nx - 1, ny - 1, nz - 1);
    2 * (ex * ey + ey * ez + ex * ez) + 2
}

/// `BuildBoxSurfaceQuads`: each grid node's cage index (-1 inside) and
/// the six faces' quads, turned outward.
pub fn box_surface_quads(nx: usize, ny: usize, nz: usize) -> (Vec<i64>, Vec<[usize; 4]>) {
    let mut grid_to_cage = vec![-1i64; nx * ny * nz];
    let mut nc = 0;
    for gi in 0..nx {
        for gj in 0..ny {
            for gk in 0..nz {
                if gi == 0 || gi == nx - 1 || gj == 0 || gj == ny - 1 || gk == 0 || gk == nz - 1 {
                    grid_to_cage[(gi * ny + gj) * nz + gk] = nc;
                    nc += 1;
                }
            }
        }
    }
    let cid = |i: usize, j: usize, k: usize| grid_to_cage[(i * ny + j) * nz + k] as usize;
    let mut quads = Vec::new();
    // x = 0 (-x outward) and x = nx - 1 (+x outward)
    for j in 0..ny - 1 {
        for k in 0..nz - 1 {
            quads.push([
                cid(0, j, k),
                cid(0, j, k + 1),
                cid(0, j + 1, k + 1),
                cid(0, j + 1, k),
            ]);
            quads.push([
                cid(nx - 1, j, k),
                cid(nx - 1, j + 1, k),
                cid(nx - 1, j + 1, k + 1),
                cid(nx - 1, j, k + 1),
            ]);
        }
    }
    // y = 0 and y = ny - 1
    for i in 0..nx - 1 {
        for k in 0..nz - 1 {
            quads.push([
                cid(i, 0, k),
                cid(i + 1, 0, k),
                cid(i + 1, 0, k + 1),
                cid(i, 0, k + 1),
            ]);
            quads.push([
                cid(i, ny - 1, k),
                cid(i, ny - 1, k + 1),
                cid(i + 1, ny - 1, k + 1),
                cid(i + 1, ny - 1, k),
            ]);
        }
    }
    // z = 0 and z = nz - 1
    for i in 0..nx - 1 {
        for j in 0..ny - 1 {
            quads.push([
                cid(i, j, 0),
                cid(i, j + 1, 0),
                cid(i + 1, j + 1, 0),
                cid(i + 1, j, 0),
            ]);
            quads.push([
                cid(i, j, nz - 1),
                cid(i + 1, j, nz - 1),
                cid(i + 1, j + 1, nz - 1),
                cid(i, j + 1, nz - 1),
            ]);
        }
    }
    (grid_to_cage, quads)
}

/// `ExtractBoundaryTriangles`: a surface's own triangles; a solid's
/// faces that belong to one tetrahedron only. (MuJoCo lists a solid's in
/// the order of its hash map; here in order of first appearance, which
/// can only matter where the closest-point query breaks a tie by triangle
/// index.)
pub fn boundary_triangles(dim: usize, elem: &[usize]) -> Vec<usize> {
    if dim == 2 {
        return elem.to_vec();
    }
    if dim != 3 {
        return Vec::new();
    }
    const TET_FACES: [[usize; 3]; 4] = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    let mut index = std::collections::HashMap::new();
    let mut faces: Vec<(usize, [usize; 3])> = Vec::new();
    for v in elem.chunks_exact(4) {
        for f in TET_FACES {
            let tri = [v[f[0]], v[f[1]], v[f[2]]];
            let mut s = tri;
            s.sort_unstable();
            let id = *index.entry(s).or_insert_with(|| {
                faces.push((0, tri));
                faces.len() - 1
            });
            faces[id].0 += 1;
        }
    }
    faces
        .iter()
        .filter(|f| f.0 == 1)
        .flat_map(|f| f.1)
        .collect()
}

/// `ShrinkWrapCage`: the box's boundary nodes projected onto the mesh's
/// surface and relaxed along it (closest point, then a tangential
/// Laplacian step, twenty rounds), collapsed edges pulled apart. Returns
/// the nodes' positions, the quads and the grid-to-cage map.
pub fn shrink_wrap(
    nx: usize,
    ny: usize,
    nz: usize,
    minmax: &[f64; 6],
    surf_verts: &[V3],
    surf_tris: &[usize],
) -> (Vec<V3>, Vec<[usize; 4]>, Vec<i64>) {
    let nc = box_surface_node_count(nx, ny, nz);
    let (grid_to_cage, cage_quads) = box_surface_quads(nx, ny, nz);
    let mut cage_pos = vec![[0.0; 3]; nc];
    for gi in 0..nx {
        for gj in 0..ny {
            for gk in 0..nz {
                let c = grid_to_cage[(gi * ny + gj) * nz + gk];
                if c < 0 {
                    continue;
                }
                let s = gi as f64 / (nx - 1) as f64;
                let t = gj as f64 / (ny - 1) as f64;
                let u = gk as f64 / (nz - 1) as f64;
                cage_pos[c as usize] = [
                    minmax[0] + s * (minmax[3] - minmax[0]),
                    minmax[1] + t * (minmax[4] - minmax[1]),
                    minmax[2] + u * (minmax[5] - minmax[2]),
                ];
            }
        }
    }
    let ntri = surf_tris.len() / 3;
    if ntri == 0 {
        return (cage_pos, cage_quads, grid_to_cage);
    }
    let (dx, dy, dz) = (
        minmax[3] - minmax[0],
        minmax[4] - minmax[1],
        minmax[5] - minmax[2],
    );
    let diag = (dx * dx + dy * dy + dz * dz).sqrt();
    if diag <= MINVAL {
        return (cage_pos, cage_quads, grid_to_cage);
    }
    let bvh = TriBvh::build(surf_verts, surf_tris, 0.0);
    // Nodes that already lie on the surface (a box, a grid) stay put.
    let mut max_init_dist: f64 = 0.0;
    for c in 0..nc {
        max_init_dist = f64::max(max_init_dist, bvh.closest_point(cage_pos[c]).0);
    }
    if max_init_dist <= 1e-9 * diag {
        return (cage_pos, cage_quads, grid_to_cage);
    }
    // One-ring neighbours from the quads.
    let mut nbrs: Vec<Vec<usize>> = vec![Vec::new(); nc];
    for q in &cage_quads {
        for k in 0..4 {
            let (a, b) = (q[k], q[(k + 1) & 3]);
            if !nbrs[a].contains(&b) {
                nbrs[a].push(b);
            }
            if !nbrs[b].contains(&a) {
                nbrs[b].push(a);
            }
        }
    }
    let neighbor_delta = |cage_pos: &[V3], c: usize, pc: V3| -> V3 {
        let mut avg = [0.0; 3];
        for &nb in &nbrs[c] {
            avg[0] += cage_pos[nb][0];
            avg[1] += cage_pos[nb][1];
            avg[2] += cage_pos[nb][2];
        }
        let inv = if nbrs[c].is_empty() {
            0.0
        } else {
            1.0 / nbrs[c].len() as f64
        };
        [
            avg[0] * inv - pc[0],
            avg[1] * inv - pc[1],
            avg[2] * inv - pc[2],
        ]
    };
    let mut normals = vec![[0.0; 3]; nc];
    let mut next_pos = vec![[0.0; 3]; nc];
    const NUM_ITERS: usize = 20;
    for iter in 0..NUM_ITERS {
        // Onto the surface.
        for c in 0..nc {
            cage_pos[c] = bvh.closest_point(cage_pos[c]).1;
        }
        if iter >= NUM_ITERS - 2 {
            continue;
        }
        // Area-weighted node normals from the quads.
        normals.iter_mut().for_each(|n| *n = [0.0; 3]);
        for q in &cage_quads {
            let (p0, p1, p2, p3) = (
                cage_pos[q[0]],
                cage_pos[q[1]],
                cage_pos[q[2]],
                cage_pos[q[3]],
            );
            let fnrm = cross(sub(p2, p0), sub(p3, p1));
            for k in 0..4 {
                normals[q[k]][0] += fnrm[0];
                normals[q[k]][1] += fnrm[1];
                normals[q[k]][2] += fnrm[2];
            }
        }
        // Tangential Laplacian smoothing.
        for c in 0..nc {
            let nrm = normals[c];
            let nlen = dot(nrm, nrm).sqrt();
            let pc = cage_pos[c];
            let mut d = neighbor_delta(&cage_pos, c, pc);
            if nlen > 1e-12 {
                let nh = [nrm[0] / nlen, nrm[1] / nlen, nrm[2] / nlen];
                let dn = dot(d, nh);
                d[0] -= dn * nh[0];
                d[1] -= dn * nh[1];
                d[2] -= dn * nh[2];
            }
            next_pos[c] = [
                pc[0] + 0.25 * d[0],
                pc[1] + 0.25 * d[1],
                pc[2] + 0.25 * d[2],
            ];
        }
        std::mem::swap(&mut cage_pos, &mut next_pos);
    }
    // Edges the snapping collapsed, or nearly, are pulled apart.
    let min_edge = 1e-2 * diag / nx.max(ny).max(nz) as f64;
    let min_edge2 = min_edge * min_edge;
    for _pass in 0..10 {
        let mut any_short = false;
        next_pos.copy_from_slice(&cage_pos);
        for c in 0..nc {
            let pc = cage_pos[c];
            let mut short_edge = false;
            for &nb in &nbrs[c] {
                let pn = cage_pos[nb];
                let d2 = (pn[0] - pc[0]) * (pn[0] - pc[0])
                    + (pn[1] - pc[1]) * (pn[1] - pc[1])
                    + (pn[2] - pc[2]) * (pn[2] - pc[2]);
                if d2 < min_edge2 {
                    short_edge = true;
                    break;
                }
            }
            if !short_edge {
                continue;
            }
            any_short = true;
            let d = neighbor_delta(&cage_pos, c, pc);
            next_pos[c] = [
                pc[0] + 0.25 * d[0],
                pc[1] + 0.25 * d[1],
                pc[2] + 0.25 * d[2],
            ];
        }
        if !any_short {
            break;
        }
        std::mem::swap(&mut cage_pos, &mut next_pos);
    }
    (cage_pos, cage_quads, grid_to_cage)
}

/// `boxSurfaceNodeId`: a boundary grid node's cage index.
fn box_surface_node_id(nx: usize, ny: usize, nz: usize, gi: usize, gj: usize, gk: usize) -> usize {
    let slice0 = ny * nz;
    if gi == 0 {
        return gj * nz + gk;
    }
    let mid_slice = 2 * (ny + nz - 2);
    if gi == nx - 1 {
        return slice0 + (nx - 2) * mid_slice + gj * nz + gk;
    }
    let base = slice0 + (gi - 1) * mid_slice;
    if gj == 0 {
        return base + gk;
    }
    if gj == ny - 1 {
        return base + nz + 2 * (ny - 2) + gk;
    }
    base + nz + 2 * (gj - 1) + if gk == nz - 1 { 1 } else { 0 }
}

/// `mj_flexCageTopo`: the cage's triangles (two per quad, split by its
/// diagonal flag), each triangle's edges, and each edge's nodes and the
/// nodes opposite it (-1 none), from the cell counts.
pub fn cage_topo(
    cellnum: [usize; 3],
    diag: &[bool],
) -> (Vec<usize>, Vec<usize>, Vec<[usize; 2]>, Vec<[i64; 2]>) {
    let [cx, cy, cz] = cellnum;
    let (nx, ny, nz) = (cx + 1, cy + 1, cz + 1);
    let nq = 2 * (cx * cy + cy * cz + cx * cz);
    let nn = nq + 2;
    let mut elem = vec![0usize; 6 * nq];
    let mut elemedge = vec![0usize; 6 * nq];
    let mut edge: Vec<[usize; 2]> = Vec::with_capacity(3 * nq);
    let mut edgeflap: Vec<[i64; 2]> = Vec::with_capacity(3 * nq);
    // Each node's edges to higher nodes (at most 8).
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); nn];
    // (mj_stretchEdges[0])
    const LOCAL_EDGE: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
    let mut emit_tri = |t: usize, v: [usize; 3]| {
        elem[3 * t..3 * t + 3].copy_from_slice(&v);
        for e in 0..3 {
            let (a, b) = (v[LOCAL_EDGE[e][0]], v[LOCAL_EDGE[e][1]]);
            let (u, w) = if a < b { (a, b) } else { (b, a) };
            let opp = v[e] as i64;
            let eid = match adj[u].iter().find(|x| x.0 == w).map(|x| x.1) {
                Some(eid) => {
                    edgeflap[eid][1] = opp;
                    eid
                }
                None => {
                    let eid = edge.len();
                    adj[u].push((w, eid));
                    edge.push([u, w]);
                    edgeflap.push([opp, -1]);
                    eid
                }
            };
            elemedge[3 * t + e] = eid;
        }
    };
    let mut qi = 0;
    let mut emit_quad = |q: [usize; 4]| {
        if !diag.get(qi).copied().unwrap_or(false) {
            emit_tri(2 * qi, [q[0], q[1], q[2]]);
            emit_tri(2 * qi + 1, [q[0], q[2], q[3]]);
        } else {
            emit_tri(2 * qi, [q[0], q[1], q[3]]);
            emit_tri(2 * qi + 1, [q[1], q[2], q[3]]);
        }
        qi += 1;
    };
    let id = |i: usize, j: usize, k: usize| box_surface_node_id(nx, ny, nz, i, j, k);
    for j in 0..cy {
        for k in 0..cz {
            emit_quad([
                id(0, j, k),
                id(0, j, k + 1),
                id(0, j + 1, k + 1),
                id(0, j + 1, k),
            ]);
            emit_quad([
                id(nx - 1, j, k),
                id(nx - 1, j + 1, k),
                id(nx - 1, j + 1, k + 1),
                id(nx - 1, j, k + 1),
            ]);
        }
    }
    for i in 0..cx {
        for k in 0..cz {
            emit_quad([
                id(i, 0, k),
                id(i + 1, 0, k),
                id(i + 1, 0, k + 1),
                id(i, 0, k + 1),
            ]);
            emit_quad([
                id(i, ny - 1, k),
                id(i, ny - 1, k + 1),
                id(i + 1, ny - 1, k + 1),
                id(i + 1, ny - 1, k),
            ]);
        }
    }
    for i in 0..cx {
        for j in 0..cy {
            emit_quad([
                id(i, j, 0),
                id(i, j + 1, 0),
                id(i + 1, j + 1, 0),
                id(i + 1, j, 0),
            ]);
            emit_quad([
                id(i, j, nz - 1),
                id(i + 1, j, nz - 1),
                id(i + 1, j + 1, nz - 1),
                id(i, j + 1, nz - 1),
            ]);
        }
    }
    drop(emit_quad);
    (elem, elemedge, edge, edgeflap)
}

/// `TriangulateCage`: each quad split along its shorter diagonal (the
/// first on a tie), and the topology that gives.
pub fn triangulate(cellnum: [usize; 3], cage_pos: &[V3], cage_quads: &[[usize; 4]]) -> Cage {
    let mut diag = Vec::with_capacity(cage_quads.len());
    for q in cage_quads {
        let (p0, p1, p2, p3) = (
            cage_pos[q[0]],
            cage_pos[q[1]],
            cage_pos[q[2]],
            cage_pos[q[3]],
        );
        let d02 = (p2[0] - p0[0]) * (p2[0] - p0[0])
            + (p2[1] - p0[1]) * (p2[1] - p0[1])
            + (p2[2] - p0[2]) * (p2[2] - p0[2]);
        let d13 = (p3[0] - p1[0]) * (p3[0] - p1[0])
            + (p3[1] - p1[1]) * (p3[1] - p1[1])
            + (p3[2] - p1[2]) * (p3[2] - p1[2]);
        diag.push(!(d02 <= d13 + 1e-12 * f64::max(1.0, f64::max(d02, d13))));
    }
    let (elem, elemedge, edges, flaps) = cage_topo(cellnum, &diag);
    Cage {
        diag,
        elem,
        elemedge,
        edges,
        flaps,
        ..Default::default()
    }
}

/// `BindVerticesToCage`: each vertex on its closest cage triangle's
/// three nodes and, when it lies off the triangle's plane, the fourth
/// node that reproduces its rest position with the smallest weights
/// (sum of absolute values, plus a quarter of the node's distance from
/// the triangle's centre over the cage's diagonal; no fit under 4 falls
/// back to the closest point). Returns the nodes, the weights and the
/// triangle (`flex_vertcell`).
pub fn bind_vertices(
    vertxpos: &[V3],
    cage_pos: &[V3],
    cage_elem: &[usize],
) -> (Vec<[usize; 4]>, Vec<[f64; 4]>, Vec<usize>) {
    let nvert = vertxpos.len();
    let nnode = cage_pos.len();
    let ntri = cage_elem.len() / 3;
    let mut vertnode = vec![[0usize; 4]; nvert];
    let mut vertweight = vec![[0.0; 4]; nvert];
    let mut vertcell = vec![0usize; nvert];
    if nvert == 0 || ntri == 0 || nnode == 0 {
        return (vertnode, vertweight, vertcell);
    }
    let (mut bmin, mut bmax) = (cage_pos[0], cage_pos[0]);
    for c in 1..nnode {
        for a in 0..3 {
            bmin[a] = f64::min(bmin[a], cage_pos[c][a]);
            bmax[a] = f64::max(bmax[a], cage_pos[c][a]);
        }
    }
    let (dx, dy, dz) = (bmax[0] - bmin[0], bmax[1] - bmin[1], bmax[2] - bmin[2]);
    let mut diag = (dx * dx + dy * dy + dz * dz).sqrt();
    if diag <= MINVAL {
        diag = 1.0;
    }
    let area2_tol = 1e-12 * diag * diag;
    let denom_tol = area2_tol * area2_tol;
    let mut tri_n = vec![[0.0; 3]; ntri];
    let mut tri_c = vec![[0.0; 3]; ntri];
    for t in 0..ntri {
        let (p0, p1, p2) = (
            cage_pos[cage_elem[3 * t]],
            cage_pos[cage_elem[3 * t + 1]],
            cage_pos[cage_elem[3 * t + 2]],
        );
        let nrm = cross(sub(p1, p0), sub(p2, p0));
        let nlen = dot(nrm, nrm).sqrt();
        if nlen > area2_tol {
            tri_n[t] = [nrm[0] / nlen, nrm[1] / nlen, nrm[2] / nlen];
        }
        for a in 0..3 {
            tri_c[t][a] = (p0[a] + p1[a] + p2[a]) / 3.0;
        }
    }
    let bvh = TriBvh::build(cage_pos, cage_elem, area2_tol);
    for vi in 0..nvert {
        let x = vertxpos[vi];
        let (_, q, ti) = bvh.closest_point(x);
        let ti = ti.max(0) as usize;
        vertcell[vi] = ti;
        let (n0, n1, n2) = (
            cage_elem[3 * ti],
            cage_elem[3 * ti + 1],
            cage_elem[3 * ti + 2],
        );
        let (p0, p1, p2) = (cage_pos[n0], cage_pos[n1], cage_pos[n2]);
        let nh = tri_n[ti];
        let tc = tri_c[ti];
        let ab = sub(p1, p0);
        let ac = sub(p2, p0);
        let ap = sub(x, p0);
        let d00 = dot(ab, ab);
        let d01 = dot(ab, ac);
        let d11 = dot(ac, ac);
        let denom = d00 * d11 - d01 * d01;
        if denom <= denom_tol {
            vertnode[vi] = [n0; 4];
            vertweight[vi] = [1.0, 0.0, 0.0, 0.0];
            continue;
        }
        let solve_bary = |r: V3| -> (f64, f64) {
            let r_ab = dot(r, ab);
            let r_ac = dot(r, ac);
            (
                (d11 * r_ab - d01 * r_ac) / denom,
                (d00 * r_ac - d01 * r_ab) / denom,
            )
        };
        let h = dot(ap, nh);
        if h.abs() <= 1e-12 * diag {
            let (u, v) = solve_bary(ap);
            vertnode[vi] = [n0, n1, n2, n0];
            vertweight[vi] = [1.0 - u - v, u, v, 0.0];
        } else {
            let mut best_n3: Option<usize> = None;
            let mut best_score = f64::INFINITY;
            let mut best_leb = f64::INFINITY;
            let mut best_w = [1.0, 0.0, 0.0, 0.0];
            for thresh in [0.05 * diag, 1e-6 * diag, 1e-12 * diag] {
                for c in 0..nnode {
                    let p3 = cage_pos[c];
                    let d3 = sub(p3, p0);
                    let h3 = dot(d3, nh);
                    if h3.abs() <= thresh {
                        continue;
                    }
                    let w3 = h / h3;
                    let res = [ap[0] - w3 * d3[0], ap[1] - w3 * d3[1], ap[2] - w3 * d3[2]];
                    let (u, v) = solve_bary(res);
                    let w0 = 1.0 - u - v - w3;
                    let leb = w0.abs() + u.abs() + v.abs() + w3.abs();
                    let dt = sub(p3, tc);
                    let score = leb + 0.25 * dot(dt, dt).sqrt() / diag;
                    if score < best_score {
                        best_score = score;
                        best_leb = leb;
                        best_n3 = Some(c);
                        best_w = [w0, u, v, w3];
                    }
                }
                if best_n3.is_some() && best_leb <= 4.0 {
                    break;
                }
            }
            match best_n3 {
                Some(n3) if best_leb <= 4.0 => {
                    vertnode[vi] = [n0, n1, n2, n3];
                    vertweight[vi] = best_w;
                }
                // No bounded four-node fit: the closest point's convex
                // weights on the triangle.
                _ => {
                    let (mut u, mut v) = solve_bary(sub(q, p0));
                    u = u.clamp(0.0, 1.0);
                    v = v.clamp(0.0, 1.0);
                    if u + v > 1.0 {
                        let s = 1.0 / (u + v);
                        u *= s;
                        v *= s;
                    }
                    vertnode[vi] = [n0, n1, n2, n0];
                    vertweight[vi] = [1.0 - u - v, u, v, 0.0];
                }
            }
        }
        // Weights at rounding level become exact zeros.
        let w = &mut vertweight[vi];
        let mut wsum = 0.0;
        let mut snapped = false;
        for j in 0..4 {
            if w[j] != 0.0 && w[j].abs() <= 1e-12 {
                w[j] = 0.0;
                snapped = true;
            }
            wsum += w[j];
        }
        if snapped && wsum.abs() > 1e-12 {
            let inv = 1.0 / wsum;
            for j in 0..4 {
                w[j] *= inv;
            }
        }
    }
    (vertnode, vertweight, vertcell)
}
