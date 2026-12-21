//! Signed-distance volumes — Cinema 4D's Volume Builder and Volume Mesher,
//! Blender's SDF grid nodes, Houdini's VDB from Polygons and VDB Combine.
//!
//! A distance grid knows, near its surface, how far each voxel is from it:
//! negative inside, positive outside. That makes booleans cheap and
//! *smooth* — two shapes melting into each other with a fillet of a given
//! size — and offsets exact within the band. Build grids with Mesh to SDF
//! or Points to SDF, combine them, then mesh with Volume to Mesh (its
//! surface at 0) or draw them with `volume_mesh`.
//!
//! Distances are stored across a band (`band` voxels on each side of the
//! surface) and the whole of the inside; an offset or a smooth union can
//! reach as far as the band and no farther.

use std::collections::{HashMap, HashSet};

use super::field::{Field, PointContext};
use super::geometry::{Geometry, PointCloud};
use super::volume::{GridKind, Volume};
use crate::math::Vector3;

/// How two distance grids combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdfOp {
    Union,
    Intersect,
    /// The first less the second.
    Difference,
}

impl SdfOp {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Union" => SdfOp::Union,
            "Intersect" | "Intersection" => SdfOp::Intersect,
            "Difference" | "Subtract" => SdfOp::Difference,
            _ => return None,
        })
    }
}

/// The polynomial smooth minimum: `min` with a fillet `k` wide.
fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

/// The rows of voxels along X inside a closed mesh, as `(j, k) → [x0, x1]
/// intervals` of world x, by even–odd crossings.
fn inside_rows(
    v: &Volume,
    tris: &[[Vector3; 3]],
    lo: [i64; 3],
    hi: [i64; 3],
) -> HashMap<(i64, i64), Vec<(f32, f32)>> {
    let mut rows: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (n, t) in tris.iter().enumerate() {
        let tlo = t[0].min(t[1]).min(t[2]);
        let thi = t[0].max(t[1]).max(t[2]);
        let (r0, r1) = (
            v.index_of(tlo - Vector3::ONE * (0.5 * v.voxel_size)),
            v.index_of(thi + Vector3::ONE * (0.5 * v.voxel_size)),
        );
        for k in r0[2].max(lo[2])..=r1[2].min(hi[2]) {
            for j in r0[1].max(lo[1])..=r1[1].min(hi[1]) {
                rows.entry((j, k)).or_default().push(n);
            }
        }
    }
    rows.into_iter()
        .map(|((j, k), list)| {
            let c = v.centre(0, j, k);
            let mut xs: Vec<f32> = Vec::new();
            for &n in &list {
                let [p0, p1, p2] = tris[n];
                let d = (p1.y - p0.y) * (p2.z - p0.z) - (p2.y - p0.y) * (p1.z - p0.z);
                if d.abs() < 1e-12 {
                    continue;
                }
                let u = ((c.y - p0.y) * (p2.z - p0.z) - (p2.y - p0.y) * (c.z - p0.z)) / d;
                let w = ((p1.y - p0.y) * (c.z - p0.z) - (c.y - p0.y) * (p1.z - p0.z)) / d;
                if u >= 0.0 && w >= 0.0 && u + w <= 1.0 {
                    xs.push(p0.x + (p1.x - p0.x) * u + (p2.x - p0.x) * w);
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            xs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            (
                (j, k),
                xs.chunks(2)
                    .filter(|c| c.len() == 2)
                    .map(|c| (c[0], c[1]))
                    .collect(),
            )
        })
        .collect()
}

/// Mesh to SDF: the closed mesh's signed distance on voxels of
/// `voxel_size`, exact within `band` voxels of its surface.
pub fn mesh_to_sdf(geometry: &Geometry, voxel_size: f32, band: u32) -> Result<Geometry, String> {
    let Some(m) = geometry.realized_mesh() else {
        return Ok(Geometry::default());
    };
    if m.positions.is_empty() {
        return Ok(Geometry::default());
    }
    let band_w = band.max(1) as f32 * voxel_size;
    let mut v = Volume::new_sdf(Vector3::ZERO, voxel_size, band_w)?;
    let tris: Vec<[Vector3; 3]> = m
        .triangle_corners()
        .iter()
        .map(|t| t.map(|c| m.positions[m.corner_verts[c] as usize]))
        .collect();
    let lo_w = m.positions.iter().fold(m.positions[0], |a, p| a.min(*p)) - Vector3::ONE * band_w;
    let hi_w = m.positions.iter().fold(m.positions[0], |a, p| a.max(*p)) + Vector3::ONE * band_w;
    let (lo, hi) = v.index_range(lo_w, hi_w)?;
    // Unsigned distance near each triangle.
    let mut near: HashMap<[i64; 3], f32> = HashMap::new();
    let mut visited = 0usize;
    for t in &tris {
        let a = v.index_of(t[0].min(t[1]).min(t[2]) - Vector3::ONE * band_w);
        let b = v.index_of(t[0].max(t[1]).max(t[2]) + Vector3::ONE * band_w);
        visited += (0..3)
            .map(|x| (b[x] - a[x] + 1) as usize)
            .product::<usize>();
        if visited > super::volume::MAX_VOXELS * 4 {
            return Err(format!("too many voxels at size {voxel_size}"));
        }
        for k in a[2]..=b[2] {
            for j in a[1]..=b[1] {
                for i in a[0]..=b[0] {
                    let p = v.centre(i, j, k);
                    let d = p.distance_to(super::sample::closest_on_triangle(p, t[0], t[1], t[2]));
                    if d < band_w {
                        let e = near.entry([i, j, k]).or_insert(f32::MAX);
                        *e = e.min(d);
                    }
                }
            }
        }
    }
    // Signs: inside the even–odd rows is negative, all of it stored.
    let rows = inside_rows(&v, &tris, lo, hi);
    let mut inside: HashSet<[i64; 3]> = HashSet::new();
    for ((j, k), spans) in &rows {
        for &(x0, x1) in spans {
            let (i0, i1) = (
                v.index_of(Vector3::new(x0, 0.0, 0.0))[0],
                v.index_of(Vector3::new(x1, 0.0, 0.0))[0],
            );
            for i in i0..=i1 {
                let px = v.centre(i, *j, *k).x;
                if px >= x0 && px <= x1 {
                    inside.insert([i, *j, *k]);
                }
            }
        }
    }
    for c in &inside {
        let d = near.get(c).copied().unwrap_or(band_w).min(band_w);
        v.set(c[0], c[1], c[2], -d);
    }
    for (c, d) in near {
        if !inside.contains(&c) {
            v.set(c[0], c[1], c[2], d.min(band_w));
        }
    }
    Ok(Geometry {
        volume: Some(v),
        ..Default::default()
    })
}

/// Points to SDF: the union of a ball of `radius` (a field on the points)
/// round each point, as distances within `band` voxels.
pub fn points_to_sdf(
    geometry: &Geometry,
    radius: &Field,
    voxel_size: f32,
    band: u32,
) -> Result<Geometry, String> {
    let pts = super::sample::all_positions(geometry);
    let band_w = band.max(1) as f32 * voxel_size;
    let mut v = Volume::new_sdf(Vector3::ZERO, voxel_size, band_w)?;
    if pts.is_empty() {
        return Ok(Geometry {
            volume: Some(v),
            ..Default::default()
        });
    }
    let attrs = if geometry.points.is_some() && geometry.mesh.is_none() && geometry.curves.is_none()
    {
        geometry
            .points
            .as_ref()
            .map(|p| p.attributes.clone())
            .unwrap_or_default()
    } else {
        Default::default()
    };
    let cloud = PointCloud {
        positions: pts.clone().into(),
        attributes: attrs,
    };
    let radii: Vec<f32> = radius
        .evaluate(&PointContext(&cloud))
        .iter()
        .map(|x| x.as_float().max(0.0))
        .collect();
    let mut visited = 0usize;
    for (c, r) in pts.iter().zip(&radii) {
        let reach = Vector3::ONE * (r + band_w);
        let (a, b) = v.index_range(*c - reach, *c + reach)?;
        visited += (0..3)
            .map(|x| (b[x] - a[x] + 1) as usize)
            .product::<usize>();
        if visited > super::volume::MAX_VOXELS * 4 {
            return Err(format!("too many voxels at size {voxel_size}"));
        }
        for k in a[2]..=b[2] {
            for j in a[1]..=b[1] {
                for i in a[0]..=b[0] {
                    let d = (v.centre(i, j, k).distance_to(*c) - r).clamp(-band_w, band_w);
                    if d < v.at(i, j, k) {
                        v.set(i, j, k, d);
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

/// The voxels of `onto`'s lattice a grid's stored voxels cover.
fn covered(onto: &Volume, g: &Volume, out: &mut HashSet<[i64; 3]>) {
    if g.voxel_size == onto.voxel_size && g.origin == onto.origin {
        out.extend(g.active().map(|(c, _)| c));
        return;
    }
    for (c, _) in g.active() {
        let p = g.centre(c[0], c[1], c[2]);
        let h = Vector3::ONE * (0.5 * g.voxel_size);
        let (a, b) = (onto.index_of(p - h), onto.index_of(p + h));
        for k in a[2]..=b[2] {
            for j in a[1]..=b[1] {
                for i in a[0]..=b[0] {
                    out.insert([i, j, k]);
                }
            }
        }
    }
}

/// A distance at a voxel of `onto`'s lattice from grid `g`.
fn distance(onto: &Volume, g: &Volume, c: [i64; 3]) -> f32 {
    if g.voxel_size == onto.voxel_size && g.origin == onto.origin {
        g.at(c[0], c[1], c[2])
    } else {
        g.sample(onto.centre(c[0], c[1], c[2]))
    }
}

/// SDF Boolean: two distance grids combined — union, intersection or
/// difference — with a fillet `smooth` wide where they meet (0 sharp). The
/// result is on the first grid's voxels, its band the larger.
pub fn boolean(a: &Volume, b: &Volume, op: SdfOp, smooth: f32) -> Result<Volume, String> {
    let as_sdf = |v: &Volume| -> Result<Volume, String> {
        if v.kind == GridKind::Sdf {
            return Ok(v.clone());
        }
        // A density grid as distances: inside where dense, a voxel's band.
        let mut s = Volume::new_sdf(v.origin, v.voxel_size, 2.0 * v.voxel_size)?;
        for (c, d) in v.active() {
            s.set(
                c[0],
                c[1],
                c[2],
                ((0.5 - d) * v.voxel_size * 2.0).clamp(-s.background, s.background),
            );
        }
        Ok(s)
    };
    let (a, b) = (as_sdf(a)?, as_sdf(b)?);
    let band = a.background.max(b.background);
    let mut out = Volume::new_sdf(a.origin, a.voxel_size, band)?;
    let mut cells: HashSet<[i64; 3]> = HashSet::new();
    covered(&out, &a, &mut cells);
    if op != SdfOp::Intersect {
        covered(&out, &b, &mut cells);
    }
    if cells.len() > super::volume::MAX_VOXELS {
        return Err(format!(
            "{} voxels; at most {}",
            cells.len(),
            super::volume::MAX_VOXELS
        ));
    }
    for c in cells {
        let (da, db) = (distance(&out, &a, c), distance(&out, &b, c));
        let d = match op {
            SdfOp::Union => smin(da, db, smooth),
            SdfOp::Intersect => smax(da, db, smooth),
            SdfOp::Difference => smax(da, -db, smooth),
        }
        .clamp(-band, band);
        if d < band {
            out.set(c[0], c[1], c[2], d);
        }
    }
    out.prune();
    Ok(out)
}

/// SDF Offset: the surface moved out by `distance` (in, when negative).
/// It can move as far as the band reaches and no farther.
pub fn offset(v: &Volume, distance: f32) -> Volume {
    let mut out = v.clone();
    let band = v.background;
    let moved: Vec<([i64; 3], f32)> = v
        .active()
        .map(|(c, d)| (c, (d - distance).clamp(-band, band)))
        .collect();
    for (c, d) in moved {
        out.set(c[0], c[1], c[2], d);
    }
    out.prune();
    out
}

/// SDF Smooth: each stored distance averaged with its six neighbours
/// `iterations` times — rounding edges and corners off.
pub fn smooth(v: &Volume, iterations: u32) -> Volume {
    let mut cur = v.clone();
    for _ in 0..iterations.min(100) {
        let mut next = cur.clone();
        let cells: Vec<[i64; 3]> = cur.active().map(|(c, _)| c).collect();
        for c in cells {
            let mut s = cur.at(c[0], c[1], c[2]);
            for (dx, dy, dz) in [
                (1, 0, 0),
                (-1, 0, 0),
                (0, 1, 0),
                (0, -1, 0),
                (0, 0, 1),
                (0, 0, -1),
            ] {
                s += cur.at(c[0] + dx, c[1] + dy, c[2] + dz);
            }
            next.set(c[0], c[1], c[2], s / 7.0);
        }
        next.prune();
        cur = next;
    }
    cur
}

/// The volume of a geometry, or an error naming the node's need.
pub(super) fn grid(g: &Geometry) -> Result<&Volume, String> {
    g.volume
        .as_ref()
        .ok_or_else(|| "the input has no volume".to_string())
}

/// Field to SDF (nTop's implicit bodies): a scalar field evaluated on the
/// voxels over `min`…`max` (`resolution` along the longest side) and taken
/// as a signed distance — negative inside — scaled by `scale`. A gyroid, a
/// formula, a falloff: any field becomes a body to combine with others.
pub fn field_to_sdf(
    field: &Field,
    min: Vector3,
    max: Vector3,
    resolution: u32,
    scale: f32,
    band: u32,
) -> Result<Geometry, String> {
    let size = max - min;
    let voxel = size.x.max(size.y).max(size.z).max(1e-6) / resolution.max(1) as f32;
    let band_w = band.max(1) as f32 * voxel;
    let mut v = Volume::new_sdf(Vector3::ZERO, voxel, band_w)?;
    let (lo, hi) = v.index_range(min, max)?;
    let mut index = Vec::new();
    for k in lo[2]..=hi[2] {
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                index.push([i, j, k]);
            }
        }
    }
    let cloud = PointCloud {
        positions: index.iter().map(|c| v.centre(c[0], c[1], c[2])).collect(),
        ..Default::default()
    };
    for (c, d) in index.iter().zip(field.evaluate(&PointContext(&cloud))) {
        let d = (d.as_float() * scale).clamp(-band_w, band_w);
        if d < band_w {
            v.set(c[0], c[1], c[2], d);
        }
    }
    Ok(Geometry {
        volume: Some(v),
        ..Default::default()
    })
}

/// The distance from `p` to the segment `ab`.
fn segment_distance(p: Vector3, a: Vector3, b: Vector3) -> f32 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance_to(a + ab * t)
}

/// Strut lattice (nTop's beam lattices, Grasshopper's Exoskeleton): every
/// edge of a mesh — or segment of a curve — a rod `thickness` across, the
/// rods melted together at their joints by a fillet `smooth` wide, as a
/// distance grid.
pub fn struts_to_sdf(
    geometry: &Geometry,
    thickness: f32,
    smooth: f32,
    voxel_size: f32,
    band: u32,
) -> Result<Geometry, String> {
    // A strut of no thickness is no shape, and a negative one would grow
    // the band it is sampled in without end.
    if !thickness.is_finite() || thickness <= 0.0 || !smooth.is_finite() || smooth < 0.0 {
        return Err(format!("thickness {thickness} and smoothing {smooth}: a thickness above zero, smoothing at least zero"));
    }
    let g = super::curve_types::poly(geometry);
    let mut segs: Vec<(Vector3, Vector3)> = Vec::new();
    if let Some(m) = g.realized_mesh() {
        segs.extend(
            m.edges()
                .iter()
                .map(|e| (m.positions[e[0] as usize], m.positions[e[1] as usize])),
        );
    }
    if let Some(c) = &g.curves {
        for k in 0..c.curves_len() {
            let r = c.points(k);
            let idx: Vec<usize> = r.clone().collect();
            for w in idx.windows(2) {
                segs.push((c.positions[w[0]], c.positions[w[1]]));
            }
            if c.cyclic[k] && idx.len() > 2 {
                segs.push((c.positions[*idx.last().unwrap()], c.positions[idx[0]]));
            }
        }
    }
    let r = thickness * 0.5;
    let band_w = band.max(1) as f32 * voxel_size + smooth;
    let mut v = Volume::new_sdf(Vector3::ZERO, voxel_size, band_w)?;
    let mut visited = 0usize;
    for (a, b) in &segs {
        let reach = Vector3::ONE * (r + band_w);
        let (lo, hi) = v.index_range(a.min(*b) - reach, a.max(*b) + reach)?;
        visited += (0..3)
            .map(|x| (hi[x] - lo[x] + 1) as usize)
            .product::<usize>();
        if visited > super::volume::MAX_VOXELS * 4 {
            return Err(format!("too many voxels at size {voxel_size}"));
        }
        for k in lo[2]..=hi[2] {
            for j in lo[1]..=hi[1] {
                for i in lo[0]..=hi[0] {
                    let d = segment_distance(v.centre(i, j, k), *a, *b) - r;
                    let cur = v.at(i, j, k);
                    let merged = smin(cur, d, smooth).clamp(-band_w, band_w);
                    if merged < cur {
                        v.set(i, j, k, merged);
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
