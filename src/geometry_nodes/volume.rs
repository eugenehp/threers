//! Volumes: a sparse density grid, as Blender's volume component — stored
//! the way OpenVDB stores one, in 8³ leaf blocks over an unbounded index
//! space, only the blocks something was written to kept — and the nodes
//! that make one from a field, points or a closed mesh, mesh its surface,
//! scatter points in it, or sample it.
//!
//! Every operation walks the active blocks, not a bounding box, so a thin
//! shell or a few scattered blobs cost what they occupy. (This is the VDB
//! *layout*; `.vdb` files are not read or written.)

use std::collections::{HashMap, HashSet};

use super::field::{Field, FieldContext, PointContext};
use super::geometry::{Column, Geometry, Mesh, PointCloud};
use crate::math::Vector3;

/// Voxels along a leaf block's side.
pub const LEAF: i64 = 8;
const LEAF_VOXELS: usize = (LEAF * LEAF * LEAF) as usize;

/// The most voxels a node may visit or store (2²⁴ ≈ 256³): a voxel size
/// too small is an error rather than an allocation that aborts a wasm page.
pub const MAX_VOXELS: usize = 1 << 24;

/// What a volume's values mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKind {
    /// Densities: 0 is empty, more is thicker.
    Density,
    /// Signed distances to a surface: negative inside, positive outside,
    /// clamped to ± the band. Inside is stored whole; voxels farther out
    /// than the band are not stored and read as the band (outside).
    Sdf,
}

/// A sparse grid. Voxel `(i, j, k)` — any integers — is centred at
/// `origin + (i + ½, j + ½, k + ½) × voxel_size`; voxels in no stored block
/// read `background` (0 for densities, the band for distances).
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    pub origin: Vector3,
    pub voxel_size: f32,
    pub kind: GridKind,
    pub background: f32,
    /// Leaf blocks by their index (voxel index ÷ 8, rounded down).
    pub blocks: HashMap<[i64; 3], Box<[f32; LEAF_VOXELS]>>,
}

fn split(i: i64) -> (i64, usize) {
    (i.div_euclid(LEAF), i.rem_euclid(LEAF) as usize)
}

impl Volume {
    /// An empty density grid.
    pub fn new(origin: Vector3, voxel_size: f32) -> Result<Volume, String> {
        if voxel_size.is_nan() || voxel_size <= 0.0 || !voxel_size.is_finite() {
            return Err(format!("voxel size {voxel_size}"));
        }
        Ok(Volume {
            origin,
            voxel_size,
            kind: GridKind::Density,
            background: 0.0,
            blocks: HashMap::new(),
        })
    }

    /// An empty signed-distance grid, distances clamped to ± `band`.
    pub fn new_sdf(origin: Vector3, voxel_size: f32, band: f32) -> Result<Volume, String> {
        let mut v = Volume::new(origin, voxel_size)?;
        v.kind = GridKind::Sdf;
        v.background = band.max(voxel_size);
        Ok(v)
    }

    /// Whether a value is inside the surface at `threshold`: denser than
    /// it, or (for distances) below it.
    pub fn inside(&self, d: f32, threshold: f32) -> bool {
        match self.kind {
            GridKind::Density => d > threshold,
            GridKind::Sdf => d < threshold,
        }
    }

    /// Voxels `(i, j, k)` over `min`…`max` (world), each from `f` at its
    /// centre, only the non-zero ones stored.
    pub fn from_fn(
        min: Vector3,
        max: Vector3,
        voxel_size: f32,
        f: impl Fn(Vector3) -> f32,
    ) -> Result<Volume, String> {
        let mut v = Volume::new(Vector3::ZERO, voxel_size)?;
        let (lo, hi) = v.index_range(min, max)?;
        for k in lo[2]..=hi[2] {
            for j in lo[1]..=hi[1] {
                for i in lo[0]..=hi[0] {
                    let d = f(v.centre(i, j, k));
                    if d != 0.0 {
                        v.set(i, j, k, d);
                    }
                }
            }
        }
        Ok(v)
    }

    /// The voxel indices whose centres lie in `min`…`max`, checked against
    /// [`MAX_VOXELS`].
    pub fn index_range(&self, min: Vector3, max: Vector3) -> Result<([i64; 3], [i64; 3]), String> {
        let lo = self.index_of(min);
        let hi = self.index_of(max);
        // Infinite bounds are the ends of `i64` here.
        let n = (0..3)
            .map(|a| hi[a].saturating_sub(lo[a]).saturating_add(1).max(0) as u128)
            .fold(1, u128::saturating_mul);
        if n > MAX_VOXELS as u128 {
            return Err(format!(
                "{n} voxels at size {}; at most {MAX_VOXELS}",
                self.voxel_size
            ));
        }
        Ok((lo, hi))
    }

    /// The voxel whose cell holds `p`.
    pub fn index_of(&self, p: Vector3) -> [i64; 3] {
        let g = (p - self.origin) * (1.0 / self.voxel_size);
        [g.x.floor() as i64, g.y.floor() as i64, g.z.floor() as i64]
    }

    pub fn centre(&self, i: i64, j: i64, k: i64) -> Vector3 {
        self.origin + Vector3::new(i as f32 + 0.5, j as f32 + 0.5, k as f32 + 0.5) * self.voxel_size
    }

    /// The value of voxel `(i, j, k)`: the background where no block is
    /// stored.
    pub fn at(&self, i: i64, j: i64, k: i64) -> f32 {
        let ((bi, li), (bj, lj), (bk, lk)) = (split(i), split(j), split(k));
        match self.blocks.get(&[bi, bj, bk]) {
            Some(b) => b[li + 8 * (lj + 8 * lk)],
            None => self.background,
        }
    }

    /// Sets a voxel, making its block when the value is not the
    /// background.
    pub fn set(&mut self, i: i64, j: i64, k: i64, d: f32) {
        let ((bi, li), (bj, lj), (bk, lk)) = (split(i), split(j), split(k));
        let at = li + 8 * (lj + 8 * lk);
        match self.blocks.get_mut(&[bi, bj, bk]) {
            Some(b) => b[at] = d,
            None if d != self.background => {
                let mut b = Box::new([self.background; LEAF_VOXELS]);
                b[at] = d;
                self.blocks.insert([bi, bj, bk], b);
            }
            None => {}
        }
    }

    /// Every stored voxel that is not the background, as `(index, value)`.
    pub fn active(&self) -> impl Iterator<Item = ([i64; 3], f32)> + '_ {
        let bg = self.background;
        self.blocks.iter().flat_map(move |(b, data)| {
            data.iter()
                .enumerate()
                .filter(move |(_, d)| **d != bg)
                .map(move |(at, d)| {
                    let (li, lj, lk) = (at % 8, (at / 8) % 8, at / 64);
                    (
                        [
                            b[0] * LEAF + li as i64,
                            b[1] * LEAF + lj as i64,
                            b[2] * LEAF + lk as i64,
                        ],
                        *d,
                    )
                })
        })
    }

    /// How many voxels are not the background.
    pub fn active_count(&self) -> usize {
        self.blocks
            .values()
            .map(|b| b.iter().filter(|d| **d != self.background).count())
            .sum()
    }

    /// Blocks left all background by later writes dropped.
    pub fn prune(&mut self) {
        let bg = self.background;
        self.blocks.retain(|_, b| b.iter().any(|d| *d != bg));
    }

    /// The density at `p`, trilinear between voxel centres.
    pub fn sample(&self, p: Vector3) -> f32 {
        let g = (p - self.origin) * (1.0 / self.voxel_size) - Vector3::new(0.5, 0.5, 0.5);
        let (x0, y0, z0) = (g.x.floor(), g.y.floor(), g.z.floor());
        let (fx, fy, fz) = (g.x - x0, g.y - y0, g.z - z0);
        let (x0, y0, z0) = (x0 as i64, y0 as i64, z0 as i64);
        let mut s = 0.0;
        for (dz, wz) in [(0, 1.0 - fz), (1, fz)] {
            for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
                for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                    s += self.at(x0 + dx, y0 + dy, z0 + dz) * wx * wy * wz;
                }
            }
        }
        s
    }

    /// The smallest and largest active voxel indices, if any.
    pub fn active_index_bounds(&self) -> Option<([i64; 3], [i64; 3])> {
        let mut it = self.active();
        let (first, _) = it.next()?;
        let (mut lo, mut hi) = (first, first);
        for (v, _) in it {
            for a in 0..3 {
                lo[a] = lo[a].min(v[a]);
                hi[a] = hi[a].max(v[a]);
            }
        }
        Some((lo, hi))
    }

    /// The world box around the active voxels' cells.
    pub fn bounds(&self) -> (Vector3, Vector3) {
        match self.active_index_bounds() {
            Some((lo, hi)) => {
                let corner = |i: [i64; 3]| {
                    self.origin
                        + Vector3::new(i[0] as f32, i[1] as f32, i[2] as f32) * self.voxel_size
                };
                (corner(lo), corner([hi[0] + 1, hi[1] + 1, hi[2] + 1]))
            }
            None => (self.origin, self.origin),
        }
    }

    /// Two grids as one, each voxel the larger density (the smaller
    /// distance): block by block when they share a lattice, else resampled
    /// at the finer voxel size. Distances unite through
    /// [`super::sdf::boolean`].
    pub fn union(&self, other: &Volume) -> Result<Volume, String> {
        if self.kind == GridKind::Sdf || other.kind == GridKind::Sdf {
            return super::sdf::boolean(self, other, super::sdf::SdfOp::Union, 0.0);
        }
        if self.voxel_size == other.voxel_size && self.origin == other.origin {
            let mut out = self.clone();
            for (key, b) in &other.blocks {
                match out.blocks.get_mut(key) {
                    Some(mine) => {
                        for (m, o) in mine.iter_mut().zip(b.iter()) {
                            *m = m.max(*o);
                        }
                    }
                    None => {
                        out.blocks.insert(*key, b.clone());
                    }
                }
            }
            return Ok(out);
        }
        let (fine, coarse) = if self.voxel_size <= other.voxel_size {
            (self, other)
        } else {
            (other, self)
        };
        let mut out = fine.clone();
        let (lo, hi) = coarse.bounds();
        let (a, b) = out.index_range(lo, hi)?;
        for k in a[2]..=b[2] {
            for j in a[1]..=b[1] {
                for i in a[0]..=b[0] {
                    let d = coarse.sample(out.centre(i, j, k));
                    if d > out.at(i, j, k) {
                        out.set(i, j, k, d);
                    }
                }
            }
        }
        Ok(out)
    }

    /// The grid carried by an affine map, resampled at the same voxel size
    /// scaled by the map's mean scale; only the active region's image is
    /// visited.
    pub fn transformed(&self, m: &crate::math::Matrix4) -> Result<Volume, String> {
        let (lo, hi) = self.bounds();
        let mut min = Vector3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut max = -min;
        for c in 0..8 {
            let p = Vector3::new(
                if c & 1 == 0 { lo.x } else { hi.x },
                if c & 2 == 0 { lo.y } else { hi.y },
                if c & 4 == 0 { lo.z } else { hi.z },
            );
            let p = p.apply_matrix4(m);
            min = min.min(p);
            max = max.max(p);
        }
        let inverse = m.invert();
        let scale = m.determinant().abs().cbrt().max(1e-12);
        let mut out = Volume::new(self.origin.apply_matrix4(m), self.voxel_size * scale)?;
        if self.kind == GridKind::Sdf {
            // Distances scale with the map; the band with them.
            out.kind = GridKind::Sdf;
            out.background = self.background * scale;
        }
        if self.blocks.is_empty() {
            return Ok(out);
        }
        // A band's worth of margin, so a distance grid's outside layer
        // comes too.
        let pad = Vector3::ONE
            * if self.kind == GridKind::Sdf {
                out.background
            } else {
                0.0
            };
        let (lo, hi) = out.index_range(min - pad, max + pad)?;
        for k in lo[2]..=hi[2] {
            for j in lo[1]..=hi[1] {
                for i in lo[0]..=hi[0] {
                    let d = self.sample(out.centre(i, j, k).apply_matrix4(&inverse));
                    let d = if self.kind == GridKind::Sdf {
                        d * scale
                    } else {
                        d
                    };
                    if d != out.background {
                        out.set(i, j, k, d);
                    }
                }
            }
        }
        Ok(out)
    }

    /// The active region as a dense block — `(densities x fastest, dims,
    /// world min, world max)` — for a 3D texture; at most `max_side`
    /// voxels a side (coarser by whole strides beyond that).
    pub fn to_dense(&self, max_side: usize) -> Option<(Vec<f32>, [usize; 3], Vector3, Vector3)> {
        let (lo, hi) = self.active_index_bounds()?;
        let span = [0, 1, 2].map(|a| (hi[a] - lo[a] + 1) as usize);
        let stride = span
            .iter()
            .map(|&s| s.div_ceil(max_side.max(1)))
            .max()
            .unwrap_or(1)
            .max(1);
        let dims = span.map(|s| s.div_ceil(stride));
        let mut out = vec![0.0f32; dims[0] * dims[1] * dims[2]];
        for (v, d) in self.active() {
            // A distance grid drawn as solid inside, soft across a voxel.
            let d = match self.kind {
                GridKind::Density => d,
                GridKind::Sdf => (0.5 - d / self.voxel_size).clamp(0.0, 1.0),
            };
            let c = [0, 1, 2].map(|a| ((v[a] - lo[a]) as usize) / stride);
            let at = c[0] + dims[0] * (c[1] + dims[1] * c[2]);
            // Coarser cells keep the mean of the voxels in them.
            out[at] += d / (stride * stride * stride) as f32;
        }
        let corner = |i: [i64; 3]| {
            self.origin + Vector3::new(i[0] as f32, i[1] as f32, i[2] as f32) * self.voxel_size
        };
        let top = [0, 1, 2].map(|a| lo[a] + (dims[a] * stride) as i64);
        Some((out, dims, corner(lo), corner(top)))
    }
}

/// Volume Cube: `density` (a field of position) on the voxels over
/// `min`…`max`, `resolution` voxels along the longest side; only the
/// non-zero voxels kept.
pub fn volume_cube(
    density: &Field,
    min: Vector3,
    max: Vector3,
    resolution: u32,
) -> Result<Geometry, String> {
    let size = max - min;
    let voxel = size.x.max(size.y).max(size.z).max(1e-6) / resolution.max(1) as f32;
    let mut v = Volume::new(min, voxel)?;
    let dims = [size.x, size.y, size.z].map(|s| (s.max(0.0) / voxel).ceil().max(1.0) as i64);
    // In u128: a huge `resolution` overflows i64 here (10⁷ cubed).
    if dims.iter().map(|d| *d as u128).product::<u128>() > MAX_VOXELS as u128 {
        return Err(format!(
            "{}×{}×{} voxels; at most {MAX_VOXELS}",
            dims[0], dims[1], dims[2]
        ));
    }
    let mut index = Vec::new();
    for k in 0..dims[2] {
        for j in 0..dims[1] {
            for i in 0..dims[0] {
                index.push([i, j, k]);
            }
        }
    }
    let cloud = PointCloud {
        positions: index.iter().map(|c| v.centre(c[0], c[1], c[2])).collect(),
        ..Default::default()
    };
    for (c, d) in index.iter().zip(density.evaluate(&PointContext(&cloud))) {
        let d = d.as_float();
        if d != 0.0 {
            v.set(c[0], c[1], c[2], d);
        }
    }
    Ok(Geometry {
        volume: Some(v),
        ..Default::default()
    })
}

/// Points to Volume: density 1 within each point's radius, falling to 0
/// over the last voxel; only the voxels near points are visited.
pub fn points_to_volume(
    geometry: &Geometry,
    voxel_size: f32,
    radius: &Field,
) -> Result<Geometry, String> {
    let pts = super::sample::all_positions(geometry);
    if pts.is_empty() {
        return Ok(Geometry::default());
    }
    let only_cloud =
        geometry.points.is_some() && geometry.mesh.is_none() && geometry.curves.is_none();
    let cloud = PointCloud {
        positions: pts.clone().into(),
        attributes: if only_cloud {
            geometry
                .points
                .as_ref()
                .map(|p| p.attributes.clone())
                .unwrap_or_default()
        } else {
            Default::default()
        },
    };
    let radii: Vec<f32> = radius
        .evaluate(&PointContext(&cloud))
        .iter()
        .map(|v| v.as_float().max(0.0))
        .collect();
    let mut v = Volume::new(Vector3::ZERO, voxel_size)?;
    let mut visited = 0usize;
    for (p, r) in pts.iter().zip(&radii) {
        let reach = Vector3::ONE * (r + voxel_size);
        let (a, b) = v.index_range(*p - reach, *p + reach)?;
        visited += (0..3)
            .map(|x| (b[x] - a[x] + 1) as usize)
            .product::<usize>();
        if visited > MAX_VOXELS {
            return Err(format!(
                "more than {MAX_VOXELS} voxels at size {voxel_size}"
            ));
        }
        for k in a[2]..=b[2] {
            for j in a[1]..=b[1] {
                for i in a[0]..=b[0] {
                    let d = v.centre(i, j, k).distance_to(*p);
                    let w = ((r - d) / voxel_size + 0.5).clamp(0.0, 1.0);
                    if w > v.at(i, j, k) {
                        v.set(i, j, k, w);
                    }
                }
            }
        }
    }
    Ok(Geometry {
        volume: Some(v),
        ..Default::default()
    })
}

/// Mesh to Volume: density 1 inside a closed mesh — each row of voxels
/// along X filled between a ray's crossings with the mesh (even–odd), so
/// the cost is rows × triangles, not voxels × triangles.
pub fn mesh_to_volume(geometry: &Geometry, voxel_size: f32) -> Result<Geometry, String> {
    let Some(m) = geometry.realized_mesh() else {
        return Ok(Geometry::default());
    };
    if m.positions.is_empty() {
        return Ok(Geometry::default());
    }
    let mut v = Volume::new(Vector3::ZERO, voxel_size)?;
    let lo = m.positions.iter().fold(m.positions[0], |a, p| a.min(*p));
    let hi = m.positions.iter().fold(m.positions[0], |a, p| a.max(*p));
    let (a, b) = v.index_range(lo, hi)?;
    let tris: Vec<[Vector3; 3]> = m
        .triangle_corners()
        .iter()
        .map(|t| t.map(|c| m.positions[m.corner_verts[c] as usize]))
        .collect();
    // Triangles bucketed by the rows their YZ bounds touch.
    let mut rows: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (n, t) in tris.iter().enumerate() {
        let tlo = t[0].min(t[1]).min(t[2]);
        let thi = t[0].max(t[1]).max(t[2]);
        let (r0, r1) = (
            v.index_of(tlo - Vector3::ONE * (0.5 * voxel_size)),
            v.index_of(thi + Vector3::ONE * (0.5 * voxel_size)),
        );
        for k in r0[2].max(a[2])..=r1[2].min(b[2]) {
            for j in r0[1].max(a[1])..=r1[1].min(b[1]) {
                rows.entry((j, k)).or_default().push(n);
            }
        }
    }
    for ((j, k), list) in rows {
        let c = v.centre(0, j, k);
        let (py, pz) = (c.y, c.z);
        let mut xs: Vec<f32> = Vec::new();
        for &n in &list {
            let [p0, p1, p2] = tris[n];
            let d = (p1.y - p0.y) * (p2.z - p0.z) - (p2.y - p0.y) * (p1.z - p0.z);
            if d.abs() < 1e-12 {
                continue;
            }
            let u = ((py - p0.y) * (p2.z - p0.z) - (p2.y - p0.y) * (pz - p0.z)) / d;
            let w = ((p1.y - p0.y) * (pz - p0.z) - (py - p0.y) * (p1.z - p0.z)) / d;
            if u >= 0.0 && w >= 0.0 && u + w <= 1.0 {
                xs.push(p0.x + (p1.x - p0.x) * u + (p2.x - p0.x) * w);
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        xs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        for pair in xs.chunks(2) {
            if let [x0, x1] = *pair {
                let (i0, i1) = (
                    v.index_of(Vector3::new(x0, py, pz))[0],
                    v.index_of(Vector3::new(x1, py, pz))[0],
                );
                for i in i0..=i1 {
                    let px = v.centre(i, j, k).x;
                    if px >= x0 && px <= x1 {
                        v.set(i, j, k, 1.0);
                    }
                }
            }
        }
    }
    Ok(Geometry {
        volume: Some(v),
        ..Default::default()
    })
}

/// Volume to Mesh: the surface where the density (or distance) crosses
/// `threshold` — for a distance grid, 0 is its surface — by
/// surface nets — a point in each cell the surface passes through (the
/// mean of where it crosses the cell's edges), a quad across each voxel
/// edge it crosses — facing out of the dense side. Only the active voxels
/// and their neighbours are looked at.
pub fn volume_to_mesh(geometry: &Geometry, threshold: f32) -> Geometry {
    let Some(v) = &geometry.volume else {
        return Geometry::default();
    };
    let inside = |c: [i64; 3]| v.inside(v.at(c[0], c[1], c[2]), threshold);
    let dense: Vec<[i64; 3]> = v
        .active()
        .filter(|(_, d)| v.inside(*d, threshold))
        .map(|(c, _)| c)
        .collect();
    // Every voxel edge with one end above the threshold and one not: from
    // each dense voxel to its six neighbours.
    let mut edges: HashSet<([i64; 3], usize)> = HashSet::new();
    for c in &dense {
        for axis in 0..3 {
            let mut up = *c;
            up[axis] += 1;
            let mut down = *c;
            down[axis] -= 1;
            if !inside(up) {
                edges.insert((*c, axis));
            }
            if !inside(down) {
                edges.insert((down, axis));
            }
        }
    }
    let mut cell_point: HashMap<[i64; 3], u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut point_of = |c: [i64; 3], positions: &mut Vec<Vector3>| -> u32 {
        *cell_point.entry(c).or_insert_with(|| {
            let corner = |n: i64| [c[0] + (n & 1), c[1] + ((n >> 1) & 1), c[2] + ((n >> 2) & 1)];
            let mut sum = Vector3::ZERO;
            let mut count = 0.0;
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
                let (da, db) = (v.at(pa[0], pa[1], pa[2]), v.at(pb[0], pb[1], pb[2]));
                if v.inside(da, threshold) != v.inside(db, threshold) {
                    let t = ((threshold - da) / (db - da)).clamp(0.0, 1.0);
                    sum = sum
                        + v.centre(pa[0], pa[1], pa[2])
                            .lerp(v.centre(pb[0], pb[1], pb[2]), t);
                    count += 1.0;
                }
            }
            positions.push(if count > 0.0 {
                sum * (1.0 / count)
            } else {
                v.centre(c[0], c[1], c[2]) + Vector3::ONE * (0.5 * v.voxel_size)
            });
            (positions.len() - 1) as u32
        })
    };
    // Sorted, so the mesh is the same from one run to the next.
    let mut edges: Vec<([i64; 3], usize)> = edges.into_iter().collect();
    edges.sort();
    let mut faces: Vec<Vec<u32>> = Vec::with_capacity(edges.len());
    for (c, axis) in edges {
        let [x, y, z] = c;
        let around: [[i64; 3]; 4] = match axis {
            0 => [[x, y - 1, z - 1], [x, y, z - 1], [x, y, z], [x, y - 1, z]],
            1 => [[x - 1, y, z - 1], [x - 1, y, z], [x, y, z], [x, y, z - 1]],
            _ => [[x - 1, y - 1, z], [x, y - 1, z], [x, y, z], [x - 1, y, z]],
        };
        let mut quad: Vec<u32> = around
            .iter()
            .map(|&c| point_of(c, &mut positions))
            .collect();
        let p: Vec<Vector3> = quad.iter().map(|&i| positions[i as usize]).collect();
        let n = (p[1] - p[0]).cross(p[2] - p[0]) + (p[2] - p[0]).cross(p[3] - p[0]);
        let mut dir = Vector3::ZERO;
        match axis {
            0 => dir.x = 1.0,
            1 => dir.y = 1.0,
            _ => dir.z = 1.0,
        }
        // Out of the dense side.
        let out_dir = if inside(c) { dir } else { -dir };
        if n.dot(out_dir) < 0.0 {
            quad.reverse();
        }
        faces.push(quad);
    }
    Geometry::from_mesh(Mesh::new(positions, &faces))
}

/// Distribute Points in Volume: random points in the voxels whose density
/// exceeds `threshold`, about `density` per unit volume times the voxel's
/// density (capped at 1).
pub fn distribute_points_in_volume(
    geometry: &Geometry,
    density: f32,
    seed: u32,
    threshold: f32,
) -> Geometry {
    let Some(v) = &geometry.volume else {
        return Geometry::default();
    };
    let cell = v.voxel_size.powi(3);
    let mut voxels: Vec<([i64; 3], f32)> = v
        .active()
        .filter(|(_, d)| v.inside(*d, threshold))
        .map(|(c, d)| (c, if v.kind == GridKind::Sdf { 1.0 } else { d }))
        .collect();
    // In index order, so the points do not depend on the hash map's.
    voxels.sort_by_key(|a| a.0);
    let mut positions = Vec::new();
    for (c, d) in voxels {
        let id = (c[0] as u32).wrapping_mul(73_856_093)
            ^ (c[1] as u32).wrapping_mul(19_349_663)
            ^ (c[2] as u32).wrapping_mul(83_492_791);
        let expected = density * cell * d.min(1.0);
        let mut count = expected.floor() as u32;
        if super::field::hash01(id, seed, 99) < expected.fract() {
            count += 1;
        }
        let base = v.centre(c[0], c[1], c[2]) - Vector3::ONE * (0.5 * v.voxel_size);
        for k in 0..count {
            let r = |ch: u32| super::field::hash01(id ^ (k << 24), seed, ch);
            positions.push(base + Vector3::new(r(0), r(1), r(2)) * v.voxel_size);
        }
    }
    let n = positions.len();
    let mut attributes = super::geometry::Attributes::new();
    attributes.insert("radius".into(), Column::Float(vec![0.05; n].into()));
    Geometry::from_points(PointCloud {
        positions: positions.into(),
        attributes,
    })
}

/// Building a Sample Volume field.
impl Field {
    pub fn sample_volume(geometry: &Geometry, position: Field) -> Field {
        Field::SampleVolume {
            geometry: std::sync::Arc::new(geometry.clone()),
            position: std::sync::Arc::new(position),
        }
    }
}

/// The density at each position of a field context, from a volume.
pub(super) fn sample_volume(
    geometry: &Geometry,
    position: &Field,
    ctx: &dyn FieldContext,
) -> Vec<super::geometry::Value> {
    let p = position.evaluate(ctx);
    match &geometry.volume {
        Some(v) => p
            .iter()
            .map(|q| super::geometry::Value::Float(v.sample(q.as_vector())))
            .collect(),
        None => vec![super::geometry::Value::Float(0.0); p.len()],
    }
}
