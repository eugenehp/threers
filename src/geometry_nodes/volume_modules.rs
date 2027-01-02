//! Clouds and plumes from modules: a few small volumes, instanced many
//! times along a skeleton, then made one grid and kept light.
//!
//! * [`merge_modules`] — every volume a geometry holds, its instances'
//!   included, resampled into a single grid. Overlapping grids cost a
//!   renderer a march through each; one grid is one march, and light
//!   scatters through it as through one cloud.
//! * [`billow`] — billowy noise worked into a volume's surface: the
//!   cauliflower of a rising plume.
//! * [`crop_to_frustum`] — what no camera ray reaches, dropped.
//! * [`coarsen`] — a volume at a fraction of its resolution with the same
//!   mass, for what is hidden or far: it still casts its shadow.
//! * [`prune_below`] — voxels too thin to see, emptied.

use super::field::{fbm, hash01};
use super::geometry::Geometry;
use super::volume::{GridKind, Volume};
use crate::math::{Matrix4, Vector3};

/// How modules that overlap are made one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    /// The denser of them (the nearer surface, for distances): modules
    /// melt into each other.
    Max,
    /// Their sum: smoke on smoke is thicker. Densities only.
    Add,
}

impl Merge {
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "Max" | "Maximum" => Merge::Max,
            "Add" => Merge::Add,
            _ => return None,
        })
    }
}

/// Every volume in a geometry with the map that places it.
fn modules(g: &Geometry, at: &Matrix4, depth: u32, out: &mut Vec<(Volume, Matrix4)>) {
    if let Some(v) = &g.volume {
        out.push((v.clone(), *at));
    }
    if depth == 0 {
        return;
    }
    if let Some(inst) = &g.instances {
        for (k, m) in inst.transforms.iter().enumerate() {
            let Some(reference) = inst.references.get(inst.reference_index[k] as usize) else {
                continue;
            };
            modules(reference, &at.multiply(m), depth - 1, out);
        }
    }
}

/// The volume's own total: density times the room it takes.
pub fn mass(v: &Volume) -> f64 {
    let cell = (v.voxel_size as f64).powi(3);
    v.active().map(|(_, d)| d as f64).sum::<f64>() * cell
}

/// All of a geometry's volumes — its own and those of its instances, each
/// where its instance puts it — as one grid of `voxel_size`. The rest of
/// the geometry is dropped: what comes back is the volume.
pub fn merge_modules(geometry: &Geometry, voxel_size: f32, how: Merge) -> Result<Geometry, String> {
    let mut found = Vec::new();
    modules(geometry, &Matrix4::identity(), 8, &mut found);
    let Some(kind) = found.first().map(|(v, _)| v.kind) else {
        return Ok(Geometry::default());
    };
    if found.iter().any(|(v, _)| v.kind != kind) {
        return Err("densities and distances cannot be merged into one grid".into());
    }
    if kind == GridKind::Sdf && how == Merge::Add {
        return Err("distances cannot be added: merge them by Max".into());
    }
    let band = found.iter().map(|(v, _)| v.background).fold(0.0, f32::max);
    let mut out = match kind {
        GridKind::Density => Volume::new(Vector3::ZERO, voxel_size)?,
        GridKind::Sdf => Volume::new_sdf(Vector3::ZERO, voxel_size, band)?,
    };
    let mut visited = 0usize;
    for (module, place) in &found {
        if module.active_count() == 0 {
            continue;
        }
        // The module's box, where its instance puts it.
        let (lo, hi) = module.bounds();
        let mut min = Vector3::ONE * f32::MAX;
        let mut max = Vector3::ONE * f32::MIN;
        for c in 0..8 {
            let p = Vector3::new(
                if c & 1 == 0 { lo.x } else { hi.x },
                if c & 2 == 0 { lo.y } else { hi.y },
                if c & 4 == 0 { lo.z } else { hi.z },
            )
            .apply_matrix4(place);
            min = min.min(p);
            max = max.max(p);
        }
        let back = place.invert();
        let (a, b) = out.index_range(min, max)?;
        visited = visited.saturating_add(
            ((b[0] - a[0] + 1) * (b[1] - a[1] + 1) * (b[2] - a[2] + 1)).max(0) as usize,
        );
        if visited > super::volume::MAX_VOXELS * 8 {
            return Err(
                "the modules cover more voxels than a merge will visit: use a larger voxel size"
                    .into(),
            );
        }
        for k in a[2]..=b[2] {
            for j in a[1]..=b[1] {
                for i in a[0]..=b[0] {
                    let d = module.sample(out.centre(i, j, k).apply_matrix4(&back));
                    if d == module.background {
                        continue;
                    }
                    let was = out.at(i, j, k);
                    let now = match (kind, how) {
                        (GridKind::Sdf, _) => was.min(d),
                        (_, Merge::Max) => was.max(d),
                        (_, Merge::Add) => was + d,
                    };
                    if now != was {
                        out.set(i, j, k, now);
                    }
                }
            }
        }
    }
    out.prune();
    Ok(Geometry {
        volume: Some(out),
        ..Default::default()
    })
}

/// Billowy noise at `p`: rounded lumps with creases between them, 0 to 1.
pub fn billowy(p: Vector3, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut norm) = (0.0, 0.5, 0.0);
    let mut q = p;
    for _ in 0..octaves.clamp(1, 8) {
        // Folded about its middle, the noise's valleys become creases.
        sum += amp * (1.0 - (2.0 * fbm(q) - 1.0).abs());
        norm += amp;
        q = q * 2.17 + Vector3::new(5.2, 1.3, 8.7);
        amp *= 0.5;
    }
    sum / norm
}

/// Billowy noise worked into a volume: its surface pushed out by up to
/// `amplitude` where the noise (of `scale` lumps a unit, `octaves` deep,
/// drifting with `time`) is high. A distance grid is moved by exactly
/// that; a density is carried outward along its own slope, so a soft edge
/// stays as soft. Done again each step of a simulation, it keeps detail a
/// solver would smooth away.
pub fn billow(
    geometry: &Geometry,
    amplitude: f32,
    scale: f32,
    octaves: u32,
    time: f32,
    seed: u32,
) -> Result<Geometry, String> {
    let Some(v) = &geometry.volume else {
        return Ok(geometry.clone());
    };
    if amplitude == 0.0 || v.active_count() == 0 {
        return Ok(geometry.clone());
    }
    let shift = Vector3::new(
        hash01(seed, 31, 0) * 61.0 + time * 0.3,
        hash01(seed, 31, 1) * 61.0 + time,
        hash01(seed, 31, 2) * 61.0 + time * 0.5,
    );
    let puff = |p: Vector3| amplitude * billowy(p * scale + shift, octaves);
    let (lo, hi) = v.bounds();
    let pad = Vector3::ONE * (amplitude.abs() + v.voxel_size);
    let mut out = v.clone();
    out.blocks.clear();
    let (a, b) = out.index_range(lo - pad, hi + pad)?;
    // The slope is taken over the reach of the push: just outside the
    // smoke there is none to follow any nearer than that.
    let h = v.voxel_size.max(amplitude.abs());
    for k in a[2]..=b[2] {
        for j in a[1]..=b[1] {
            for i in a[0]..=b[0] {
                let p = out.centre(i, j, k);
                let d = match v.kind {
                    GridKind::Sdf => {
                        let d = v.sample(p);
                        // Outside the band nothing is known to move.
                        if d >= v.background {
                            d
                        } else {
                            d - puff(p)
                        }
                    }
                    GridKind::Density => {
                        // Downhill is out: read what was that far in.
                        let g = Vector3::new(
                            v.sample(p + Vector3::RIGHT * h) - v.sample(p - Vector3::RIGHT * h),
                            v.sample(p + Vector3::UP * h) - v.sample(p - Vector3::UP * h),
                            v.sample(p + Vector3::new(0.0, 0.0, h))
                                - v.sample(p - Vector3::new(0.0, 0.0, h)),
                        );
                        if g.length() > 1e-9 {
                            v.sample(p + g.normalize() * puff(p))
                        } else {
                            v.sample(p)
                        }
                    }
                };
                if d != out.background {
                    out.set(i, j, k, d);
                }
            }
        }
    }
    out.prune();
    let mut g = geometry.clone();
    g.volume = Some(out);
    Ok(g)
}

/// The volume with everything outside a camera's view emptied.
/// `view_projection` is the camera's projection times its view (depth 0
/// to 1); `padding` keeps that share more round the edges of the frame,
/// for motion and for what shadows into view.
pub fn crop_to_frustum(geometry: &Geometry, view_projection: &Matrix4, padding: f32) -> Geometry {
    let Some(v) = &geometry.volume else {
        return geometry.clone();
    };
    let e = &view_projection.elements;
    let edge = 1.0 + padding.max(0.0);
    let seen = |p: Vector3| {
        let x = e[0] * p.x + e[4] * p.y + e[8] * p.z + e[12];
        let y = e[1] * p.x + e[5] * p.y + e[9] * p.z + e[13];
        let z = e[2] * p.x + e[6] * p.y + e[10] * p.z + e[14];
        let w = e[3] * p.x + e[7] * p.y + e[11] * p.z + e[15];
        w > 0.0 && x.abs() <= edge * w && y.abs() <= edge * w && z >= 0.0 && z <= w
    };
    let mut out = v.clone();
    let gone: Vec<[i64; 3]> = (v.active())
        .filter(|(i, _)| !seen(v.centre(i[0], i[1], i[2])))
        .map(|(i, _)| i)
        .collect();
    for i in gone {
        out.set(i[0], i[1], i[2], v.background);
    }
    out.prune();
    let mut g = geometry.clone();
    g.volume = Some(out);
    g
}

/// The volume at `factor` times the voxel size: each new voxel the mean
/// of the `factor³` it covers, so a density keeps its mass — the same
/// shadow and the same absorption from a grid `factor³` times lighter.
pub fn coarsen(geometry: &Geometry, factor: u32) -> Result<Geometry, String> {
    let Some(v) = &geometry.volume else {
        return Ok(geometry.clone());
    };
    if factor <= 1 {
        return Ok(geometry.clone());
    }
    let f = factor.min(64) as i64;
    let mut out = v.clone();
    out.blocks.clear();
    out.voxel_size = v.voxel_size * f as f32;
    // Sums first: the cells a coarse voxel covers that are not stored are
    // background.
    let mut sums: std::collections::HashMap<[i64; 3], f32> = std::collections::HashMap::new();
    for (i, d) in v.active() {
        let key = [i[0].div_euclid(f), i[1].div_euclid(f), i[2].div_euclid(f)];
        *sums.entry(key).or_insert(0.0) += d - v.background;
    }
    let cells = (f * f * f) as f32;
    for (key, sum) in sums {
        let d = v.background + sum / cells;
        if d != out.background {
            out.set(key[0], key[1], key[2], d);
        }
    }
    let mut g = geometry.clone();
    g.volume = Some(out);
    Ok(g)
}

/// Densities under `threshold` emptied, and the blocks that leaves empty
/// dropped. Distances are left as they are.
pub fn prune_below(geometry: &Geometry, threshold: f32) -> Geometry {
    let Some(v) = &geometry.volume else {
        return geometry.clone();
    };
    if v.kind != GridKind::Density {
        return geometry.clone();
    }
    let mut out = v.clone();
    for b in out.blocks.values_mut() {
        for d in b.iter_mut() {
            if *d < threshold {
                *d = 0.0;
            }
        }
    }
    out.prune();
    let mut g = geometry.clone();
    g.volume = Some(out);
    g
}
