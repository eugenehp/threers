//! Voxels you can carve away and build up: a density grid cut into chunks,
//! carved by spheres and capsules (a drill's burr, a rongeur's bite, a
//! shovel), meshed again only where it changed.
//!
//! The grid holds a density at each point, 1 solid and 0 empty, and the
//! surface is where it crosses ½. Tools set it from their own distance
//! field, `½ + (r − d) / cell` clamped, so a cut lands between grid points
//! where the tool's edge is rather than on them, and a slow pass of a small
//! burr removes a little at a time instead of a voxel at a time.
//!
//! Meshing is surface nets ([`surface_nets`]): a vertex in each cell the
//! surface crosses, at the mean of its edges' crossings, and a quad across
//! each crossed grid edge. Every chunk meshes the cells it owns and the edges
//! whose lower end it owns, reading its neighbours' samples where a quad
//! reaches over; the vertices are computed from the same samples on either
//! side, so chunks meet without a seam and a carve re-meshes only the chunks
//! it touched ([`Sculpt::dirty_chunks`]).
//!
//! It also answers what collisions need: [`Sculpt::solid`] at a point, the
//! surface's [`normal`](Sculpt::normal), and where a moving point first meets
//! it ([`Sculpt::segment_hit`]), so a tool can be stopped at the surface.
//!
//! ```
//! use threers::math::Vector3;
//! use threers::sculpt::Sculpt;
//!
//! // a 40 mm block, 1 mm cells, solid
//! let mut s = Sculpt::from_fn(Vector3::new(0.0, 0.0, 0.0), 1.0, [41, 41, 41], |_| 1.0);
//! let removed = s.carve_sphere(Vector3::new(20.0, 20.0, 20.0), 5.0);
//! // a 5 mm ball's volume, to a few per cent
//! let ball = 4.0 / 3.0 * std::f32::consts::PI * 125.0;
//! assert!((removed - ball).abs() < 0.05 * ball, "{removed}");
//! assert!(!s.solid(Vector3::new(20.0, 20.0, 23.0)));
//! assert!(!s.dirty_chunks().is_empty());
//! ```

use crate::math::Vector3;

/// A triangle mesh from [`surface_nets`] or [`Sculpt::mesh_chunk`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetMesh {
    pub positions: Vec<[f32; 3]>,
    /// Outward (toward lower density), unit.
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl NetMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

/// A carvable density grid. `dims` are grid points along x, y, z (x
/// fastest), `cell` the spacing, `origin` the first point.
#[derive(Clone, Debug)]
pub struct Sculpt {
    pub origin: Vector3,
    pub cell: f32,
    pub dims: [usize; 3],
    density: Vec<f32>,
    /// Cells along a chunk's edge.
    chunk: usize,
    chunks: [usize; 3],
    dirty: Vec<bool>,
}

impl Sculpt {
    /// Empty everywhere.
    pub fn new(origin: Vector3, cell: f32, dims: [usize; 3]) -> Self {
        let dims = dims.map(|d| d.max(2));
        let chunk = 16;
        let chunks = dims.map(|d| (d - 1).div_ceil(chunk));
        let n = chunks[0] * chunks[1] * chunks[2];
        Self {
            origin,
            cell,
            dims,
            density: vec![0.0; dims[0] * dims[1] * dims[2]],
            chunk,
            chunks,
            dirty: vec![true; n],
        }
    }

    /// With the density `f` gives at each grid point (clamped to 0–1).
    pub fn from_fn(
        origin: Vector3,
        cell: f32,
        dims: [usize; 3],
        f: impl Fn(Vector3) -> f32,
    ) -> Self {
        let mut s = Self::new(origin, cell, dims);
        for k in 0..s.dims[2] {
            for j in 0..s.dims[1] {
                for i in 0..s.dims[0] {
                    let at = s.index(i, j, k);
                    s.density[at] = f(s.point(i, j, k)).clamp(0.0, 1.0);
                }
            }
        }
        s
    }

    /// With densities given point by point (x fastest; clamped to 0–1).
    pub fn from_densities(origin: Vector3, cell: f32, dims: [usize; 3], values: Vec<f32>) -> Self {
        let mut s = Self::new(origin, cell, dims);
        assert_eq!(values.len(), s.density.len(), "one density a grid point");
        s.density = values.into_iter().map(|v| v.clamp(0.0, 1.0)).collect();
        s
    }

    fn index(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.dims[1] + j) * self.dims[0] + i
    }

    /// Grid point `(i, j, k)`'s position.
    pub fn point(&self, i: usize, j: usize, k: usize) -> Vector3 {
        self.origin + Vector3::new(i as f32, j as f32, k as f32) * self.cell
    }

    /// The density at a grid point.
    pub fn density(&self, i: usize, j: usize, k: usize) -> f32 {
        self.density[self.index(i, j, k)]
    }

    /// All the densities (x fastest).
    pub fn densities(&self) -> &[f32] {
        &self.density
    }

    /// The density at `p`, trilinear between grid points; 0 outside the grid.
    pub fn sample(&self, p: Vector3) -> f32 {
        let g = (p - self.origin) * (1.0 / self.cell);
        let (gx, gy, gz) = (g.x.floor(), g.y.floor(), g.z.floor());
        if gx < 0.0 || gy < 0.0 || gz < 0.0 {
            return 0.0;
        }
        let (i, j, k) = (gx as usize, gy as usize, gz as usize);
        if i + 1 >= self.dims[0] || j + 1 >= self.dims[1] || k + 1 >= self.dims[2] {
            return 0.0;
        }
        let (fx, fy, fz) = (g.x - gx, g.y - gy, g.z - gz);
        let d = |a: usize, b: usize, c: usize| self.density[self.index(i + a, j + b, k + c)];
        let x00 = d(0, 0, 0) + (d(1, 0, 0) - d(0, 0, 0)) * fx;
        let x10 = d(0, 1, 0) + (d(1, 1, 0) - d(0, 1, 0)) * fx;
        let x01 = d(0, 0, 1) + (d(1, 0, 1) - d(0, 0, 1)) * fx;
        let x11 = d(0, 1, 1) + (d(1, 1, 1) - d(0, 1, 1)) * fx;
        let y0 = x00 + (x10 - x00) * fy;
        let y1 = x01 + (x11 - x01) * fy;
        y0 + (y1 - y0) * fz
    }

    /// Whether `p` is inside (density at least ½).
    pub fn solid(&self, p: Vector3) -> bool {
        self.sample(p) >= 0.5
    }

    /// The surface's outward normal near `p` (down the density's slope);
    /// zero where the density is flat.
    pub fn normal(&self, p: Vector3) -> Vector3 {
        let h = self.cell * 0.5;
        let g = Vector3::new(
            self.sample(p + Vector3::new(h, 0.0, 0.0)) - self.sample(p - Vector3::new(h, 0.0, 0.0)),
            self.sample(p + Vector3::new(0.0, h, 0.0)) - self.sample(p - Vector3::new(0.0, h, 0.0)),
            self.sample(p + Vector3::new(0.0, 0.0, h)) - self.sample(p - Vector3::new(0.0, 0.0, h)),
        );
        let l = g.length();
        if l < 1e-9 {
            Vector3::new(0.0, 0.0, 0.0)
        } else {
            g * (-1.0 / l)
        }
    }

    /// Where a point moving from `a` to `b` first enters the solid: the
    /// fraction of the way, the point (on the surface, to a hundredth of a
    /// cell) and the outward normal there. `None` if it stays outside, or
    /// starts inside.
    pub fn segment_hit(&self, a: Vector3, b: Vector3) -> Option<(f32, Vector3, Vector3)> {
        if self.solid(a) {
            return None;
        }
        let len = a.distance_to(b);
        let steps = ((len / (self.cell * 0.25)).ceil() as usize).max(1);
        let mut prev = 0.0f32;
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            if self.solid(a.lerp(b, t)) {
                let (mut lo, mut hi) = (prev, t);
                for _ in 0..12 {
                    let mid = 0.5 * (lo + hi);
                    if self.solid(a.lerp(b, mid)) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let p = a.lerp(b, lo);
                return Some((lo, p, self.normal(p)));
            }
            prev = t;
        }
        None
    }

    /// Solid volume (density summed over the grid, cell³ each).
    pub fn volume(&self) -> f32 {
        self.density.iter().sum::<f32>() * self.cell.powi(3)
    }

    /// Sets each grid point near a tool from the tool's distance `dist(p)`
    /// (negative inside it), within `reach` of `center`: `carve` lowers the
    /// density to what the tool leaves, else raises it. The volume changed.
    fn apply(
        &mut self,
        center: Vector3,
        reach: f32,
        carve: bool,
        dist: impl Fn(Vector3) -> f32,
    ) -> f32 {
        let lo = (center - Vector3::new(reach, reach, reach) - self.origin) * (1.0 / self.cell);
        let hi = (center + Vector3::new(reach, reach, reach) - self.origin) * (1.0 / self.cell);
        let range = |l: f32, h: f32, n: usize| -> Option<(usize, usize)> {
            let a = l.floor().max(0.0) as usize;
            let b = (h.ceil().max(0.0) as usize).min(n - 1);
            if l > (n - 1) as f32 || h < 0.0 || a > b {
                None
            } else {
                Some((a, b))
            }
        };
        let (Some((i0, i1)), Some((j0, j1)), Some((k0, k1))) = (
            range(lo.x, hi.x, self.dims[0]),
            range(lo.y, hi.y, self.dims[1]),
            range(lo.z, hi.z, self.dims[2]),
        ) else {
            return 0.0;
        };
        let mut changed = 0.0;
        for k in k0..=k1 {
            for j in j0..=j1 {
                for i in i0..=i1 {
                    // the tool's own density here: 1 well inside, 0 well outside
                    let tool = (0.5 - dist(self.point(i, j, k)) / self.cell).clamp(0.0, 1.0);
                    if tool <= 0.0 {
                        continue;
                    }
                    let at = self.index(i, j, k);
                    let old = self.density[at];
                    let new = if carve {
                        old.min(1.0 - tool)
                    } else {
                        old.max(tool)
                    };
                    if new != old {
                        self.density[at] = new;
                        changed += (old - new).abs();
                        self.touch(i, j, k);
                    }
                }
            }
        }
        changed * self.cell.powi(3)
    }

    /// Marks the chunks whose surface can change with grid point `(i, j, k)`:
    /// it moves the vertices of the cells either side of it, and those are
    /// used by the quads of edges starting a point below it to a point above.
    fn touch(&mut self, i: usize, j: usize, k: usize) {
        let span = |p: usize, n: usize| {
            (
                p.saturating_sub(1) / self.chunk,
                ((p + 1) / self.chunk).min(n - 1),
            )
        };
        let (ci, cj, ck) = (
            span(i, self.chunks[0]),
            span(j, self.chunks[1]),
            span(k, self.chunks[2]),
        );
        for c in ck.0..=ck.1 {
            for b in cj.0..=cj.1 {
                for a in ci.0..=ci.1 {
                    let at = (c * self.chunks[1] + b) * self.chunks[0] + a;
                    self.dirty[at] = true;
                }
            }
        }
    }

    /// Removes a ball. The volume taken out.
    pub fn carve_sphere(&mut self, c: Vector3, r: f32) -> f32 {
        self.apply(c, r + self.cell, true, |p| p.distance_to(c) - r)
    }

    /// Removes a capsule (a burr's sweep from `a` to `b`). The volume taken out.
    pub fn carve_capsule(&mut self, a: Vector3, b: Vector3, r: f32) -> f32 {
        let mid = a.lerp(b, 0.5);
        let reach = 0.5 * a.distance_to(b) + r + self.cell;
        self.apply(mid, reach, true, |p| capsule_distance(p, a, b) - r)
    }

    /// Fills a ball. The volume added.
    pub fn add_sphere(&mut self, c: Vector3, r: f32) -> f32 {
        self.apply(c, r + self.cell, false, |p| p.distance_to(c) - r)
    }

    /// How many chunks there are (`mesh_chunk` takes 0..this).
    pub fn chunk_count(&self) -> usize {
        self.dirty.len()
    }

    /// The chunks changed since they were last meshed.
    pub fn dirty_chunks(&self) -> Vec<usize> {
        (0..self.dirty.len()).filter(|&c| self.dirty[c]).collect()
    }

    /// Marks a chunk meshed.
    pub fn clean(&mut self, chunk: usize) {
        self.dirty[chunk] = false;
    }

    /// One chunk's surface (the cells it owns, and the grid edges whose lower
    /// end it owns), in the grid's space.
    pub fn mesh_chunk(&self, chunk: usize) -> NetMesh {
        let a = chunk % self.chunks[0];
        let b = (chunk / self.chunks[0]) % self.chunks[1];
        let c = chunk / (self.chunks[0] * self.chunks[1]);
        let lo = [a * self.chunk, b * self.chunk, c * self.chunk];
        let hi = [0, 1, 2].map(|x| ((([a, b, c][x]) + 1) * self.chunk).min(self.dims[x] - 1));
        nets(
            &self.density,
            self.dims,
            self.origin,
            self.cell,
            0.5,
            lo,
            hi,
        )
    }

    /// The whole surface at once.
    pub fn mesh(&self) -> NetMesh {
        surface_nets(&self.density, self.dims, self.origin, self.cell, 0.5)
    }
}

/// Distance from `p` to the segment `a`–`b`.
pub fn capsule_distance(p: Vector3, a: Vector3, b: Vector3) -> f32 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    let t = if l2 < 1e-12 {
        0.0
    } else {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    };
    p.distance_to(a + ab * t)
}

/// The surface where a field of values at grid points crosses `iso` (inside
/// above it), by surface nets. `dims` grid points, x fastest.
pub fn surface_nets(
    field: &[f32],
    dims: [usize; 3],
    origin: Vector3,
    cell: f32,
    iso: f32,
) -> NetMesh {
    nets(
        field,
        dims,
        origin,
        cell,
        iso,
        [0; 3],
        [0, 1, 2].map(|a| dims[a] - 1),
    )
}

/// Surface nets with the quads of the grid edges whose lower end is a point
/// in `lo..hi` (half open, so chunks side by side share none); their cells
/// (cell `i` spans points `i..=i+1`) are `lo − 1 .. hi`.
fn nets(
    field: &[f32],
    dims: [usize; 3],
    origin: Vector3,
    cell: f32,
    iso: f32,
    lo: [usize; 3],
    hi: [usize; 3],
) -> NetMesh {
    let idx = |i: usize, j: usize, k: usize| (k * dims[1] + j) * dims[0] + i;
    let cells = [0, 1, 2].map(|a| dims[a].saturating_sub(1));
    let value = |i: usize, j: usize, k: usize| field[idx(i, j, k)];
    let grad = |p: [f32; 3]| -> [f32; 3] {
        // the field's slope at a point inside the grid, from its cell's corners
        let g = [0, 1, 2].map(|a| {
            ((p[a] - [origin.x, origin.y, origin.z][a]) / cell)
                .clamp(0.0, (dims[a] - 1) as f32 - 1e-3)
        });
        let (i, j, k) = (
            g[0].floor() as usize,
            g[1].floor() as usize,
            g[2].floor() as usize,
        );
        let (i, j, k) = (i.min(dims[0] - 2), j.min(dims[1] - 2), k.min(dims[2] - 2));
        let f = [g[0] - i as f32, g[1] - j as f32, g[2] - k as f32];
        let v = |a: usize, b: usize, c: usize| value(i + a, j + b, k + c);
        let lerp = |x: f32, y: f32, t: f32| x + (y - x) * t;
        let dx = lerp(
            lerp(v(1, 0, 0) - v(0, 0, 0), v(1, 1, 0) - v(0, 1, 0), f[1]),
            lerp(v(1, 0, 1) - v(0, 0, 1), v(1, 1, 1) - v(0, 1, 1), f[1]),
            f[2],
        );
        let dy = lerp(
            lerp(v(0, 1, 0) - v(0, 0, 0), v(1, 1, 0) - v(1, 0, 0), f[0]),
            lerp(v(0, 1, 1) - v(0, 0, 1), v(1, 1, 1) - v(1, 0, 1), f[0]),
            f[2],
        );
        let dz = lerp(
            lerp(v(0, 0, 1) - v(0, 0, 0), v(1, 0, 1) - v(1, 0, 0), f[0]),
            lerp(v(0, 1, 1) - v(0, 1, 0), v(1, 1, 1) - v(1, 1, 0), f[0]),
            f[1],
        );
        [dx, dy, dz]
    };
    let mut out = NetMesh::default();
    // vertices of the cells the chunk's quads use: its own and one layer below
    let vlo = lo.map(|x| x.saturating_sub(1));
    let vdims = [0, 1, 2].map(|a| hi[a].min(cells[a]) - vlo[a] + 1);
    let mut vert = vec![u32::MAX; vdims[0] * vdims[1] * vdims[2]];
    let mut cell_vertex = |i: usize, j: usize, k: usize, out: &mut NetMesh| -> Option<u32> {
        if i >= cells[0] || j >= cells[1] || k >= cells[2] || i < vlo[0] || j < vlo[1] || k < vlo[2]
        {
            return None;
        }
        let slot = ((k - vlo[2]) * vdims[1] + (j - vlo[1])) * vdims[0] + (i - vlo[0]);
        if vert[slot] != u32::MAX {
            return Some(vert[slot]);
        }
        let corner = |n: usize| (i + (n & 1), j + ((n >> 1) & 1), k + ((n >> 2) & 1));
        let mut sum = [0.0f32; 3];
        let mut count = 0;
        for (a, b) in [
            (0, 1),
            (2, 3),
            (4, 5),
            (6, 7),
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ] {
            let (pa, pb) = (corner(a), corner(b));
            let (va, vb) = (value(pa.0, pa.1, pa.2), value(pb.0, pb.1, pb.2));
            if (va >= iso) != (vb >= iso) {
                let t = (iso - va) / (vb - va);
                for (x, (ca, cb)) in [(pa.0, pb.0), (pa.1, pb.1), (pa.2, pb.2)]
                    .into_iter()
                    .enumerate()
                {
                    sum[x] += ca as f32 + (cb as f32 - ca as f32) * t;
                }
                count += 1;
            }
        }
        if count == 0 {
            return None;
        }
        let p = [
            origin.x + sum[0] / count as f32 * cell,
            origin.y + sum[1] / count as f32 * cell,
            origin.z + sum[2] / count as f32 * cell,
        ];
        let g = grad(p);
        let l = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt().max(1e-12);
        out.positions.push(p);
        out.normals.push(g.map(|x| -x / l));
        vert[slot] = (out.positions.len() - 1) as u32;
        Some(vert[slot])
    };
    // each grid edge from a point in lo..hi along +axis
    for k in lo[2]..hi[2] {
        for j in lo[1]..hi[1] {
            for i in lo[0]..hi[0] {
                let inside = value(i, j, k) >= iso;
                for axis in 0..3 {
                    let (ni, nj, nk) = [(i + 1, j, k), (i, j + 1, k), (i, j, k + 1)][axis];
                    if ni >= dims[0] || nj >= dims[1] || nk >= dims[2] {
                        continue;
                    }
                    if inside == (value(ni, nj, nk) >= iso) {
                        continue;
                    }
                    // the four cells round the edge
                    let (u, v) = [(1, 2), (2, 0), (0, 1)][axis];
                    let base = [i, j, k];
                    if base[u] == 0 || base[v] == 0 {
                        continue;
                    }
                    let at = |du: usize, dv: usize| {
                        let mut c = base;
                        c[u] = c[u] + du - 1;
                        c[v] = c[v] + dv - 1;
                        c
                    };
                    let quad = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
                    let ids: Vec<u32> = quad
                        .iter()
                        .filter_map(|c| cell_vertex(c[0], c[1], c[2], &mut out))
                        .collect();
                    if ids.len() != 4 {
                        continue;
                    }
                    // wound outward (toward the empty side), split along the
                    // diagonal whose two triangles best agree with the surface's
                    // normals (a twisted quad split the other way folds inward)
                    let q = if inside {
                        [ids[0], ids[1], ids[2], ids[3]]
                    } else {
                        [ids[0], ids[3], ids[2], ids[1]]
                    };
                    let pos = |i: u32| out.positions[i as usize];
                    let nrm = |i: u32| out.normals[i as usize];
                    let agree = |a: u32, b: u32, c: u32| {
                        let (pa, pb, pc) = (pos(a), pos(b), pos(c));
                        let e1 = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
                        let e2 = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
                        let n = [
                            e1[1] * e2[2] - e1[2] * e2[1],
                            e1[2] * e2[0] - e1[0] * e2[2],
                            e1[0] * e2[1] - e1[1] * e2[0],
                        ];
                        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
                        let m = [0, 1, 2].map(|k| nrm(a)[k] + nrm(b)[k] + nrm(c)[k]);
                        (n[0] * m[0] + n[1] * m[1] + n[2] * m[2]) / l
                    };
                    let first = agree(q[0], q[1], q[2]).min(agree(q[0], q[2], q[3]));
                    let second = agree(q[1], q[2], q[3]).min(agree(q[1], q[3], q[0]));
                    let tris = if first >= second {
                        [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]
                    } else {
                        [[q[1], q[2], q[3]], [q[1], q[3], q[0]]]
                    };
                    // none of no area (where the surface passes through grid
                    // points, neighbouring cells' vertices coincide)
                    let tiny = (cell * cell * 1e-6).powi(2);
                    for t in tris {
                        let (pa, pb, pc) = (pos(t[0]), pos(t[1]), pos(t[2]));
                        let e1 = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
                        let e2 = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
                        let n = [
                            e1[1] * e2[2] - e1[2] * e2[1],
                            e1[2] * e2[0] - e1[0] * e2[2],
                            e1[0] * e2[1] - e1[1] * e2[0],
                        ];
                        if n[0] * n[0] + n[1] * n[1] + n[2] * n[2] > tiny {
                            out.indices.extend_from_slice(&t);
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::new(x, y, z)
    }

    fn ball(r: f32) -> Sculpt {
        Sculpt::from_fn(v(-20.0, -20.0, -20.0), 1.0, [41, 41, 41], |p| {
            0.5 + (r - p.length())
        })
    }

    fn area(m: &NetMesh) -> f32 {
        m.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = |i: u32| {
                    v(
                        m.positions[i as usize][0],
                        m.positions[i as usize][1],
                        m.positions[i as usize][2],
                    )
                };
                0.5 * (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length()
            })
            .sum()
    }

    #[test]
    fn a_ball_meshes_round_closed_and_outward() {
        let s = ball(12.3);
        let m = s.mesh();
        // on the sphere, and its area 4πr²
        for p in &m.positions {
            assert!((v(p[0], p[1], p[2]).length() - 12.3).abs() < 0.35);
        }
        let a = area(&m);
        assert!(
            (a - 4.0 * std::f32::consts::PI * 12.3 * 12.3).abs() < 0.05 * a,
            "area {a}"
        );
        // closed: every edge in two triangles (none dropped here: the radius
        // falls between grid points)
        let mut edges = std::collections::HashMap::new();
        for t in m.indices.as_chunks::<3>().0 {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        assert!(edges.values().all(|&n| n == 2));
        // wound outward
        let p = |i: u32| {
            v(
                m.positions[i as usize][0],
                m.positions[i as usize][1],
                m.positions[i as usize][2],
            )
        };
        let bad: Vec<_> = m
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).dot(p(t[0])) <= 0.0)
            .collect();
        let inward = bad.len();
        assert_eq!(
            inward,
            0,
            "{inward} of {} triangles face in",
            m.triangle_count()
        );
        // and the vertex normals point out
        assert!(m
            .normals
            .iter()
            .zip(&m.positions)
            .all(|(n, q)| v(n[0], n[1], n[2]).dot(v(q[0], q[1], q[2])) > 0.0));
    }

    #[test]
    fn chunks_together_are_the_whole_surface() {
        let mut s = ball(15.0);
        s.carve_sphere(v(0.0, 0.0, 15.0), 6.0);
        let whole = s.mesh();
        let mut tris = 0;
        let mut a = 0.0;
        for c in 0..s.chunk_count() {
            let m = s.mesh_chunk(c);
            tris += m.triangle_count();
            a += area(&m);
        }
        assert_eq!(tris, whole.triangle_count());
        assert!((a - area(&whole)).abs() < 1e-2 * area(&whole));
    }

    #[test]
    fn carving_removes_what_the_tool_covers_and_marks_only_its_chunks() {
        let mut s = ball(15.0);
        for c in 0..s.chunk_count() {
            s.clean(c);
        }
        let before = s.volume();
        let removed = s.carve_capsule(v(-5.0, 0.0, 14.0), v(5.0, 0.0, 14.0), 2.0);
        assert!(removed > 20.0, "{removed}");
        assert!(
            (before - s.volume() - removed).abs() < 1e-3 * before,
            "{} vs {removed}",
            before - s.volume()
        );
        assert!(!s.solid(v(0.0, 0.0, 13.5)));
        assert!(s.solid(v(0.0, 0.0, 10.0)));
        let dirty = s.dirty_chunks();
        assert!(!dirty.is_empty() && dirty.len() < s.chunk_count());
        // adding back fills it again
        s.add_sphere(v(0.0, 0.0, 13.5), 2.5);
        assert!(s.solid(v(0.0, 0.0, 13.5)));
    }

    #[test]
    fn a_moving_point_stops_at_the_surface() {
        let s = ball(10.0);
        let (t, p, n) = s.segment_hit(v(0.0, 0.0, 18.0), v(0.0, 0.0, 0.0)).unwrap();
        assert!(t > 0.0 && t < 1.0);
        assert!((p.z - 10.0).abs() < 0.1, "{p:?}");
        assert!(n.z > 0.95, "{n:?}");
        assert!(s
            .segment_hit(v(0.0, 0.0, 18.0), v(0.0, 18.0, 18.0))
            .is_none());
    }
}
