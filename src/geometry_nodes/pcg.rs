//! Point tools from Unreal's PCG graphs: sample points, then thin and
//! filter them — Self Pruning (no two closer than their radii, the higher
//! priority kept), Density Filter, Difference (points inside or near
//! another geometry removed) — and spawn meshes on them by weighted random
//! choice.

use std::collections::HashMap;

use super::field::{Binary, Compare, Field, PointContext};
use super::geometry::{Geometry, PointCloud};
use crate::math::Vector3;

fn cloud(geometry: &Geometry) -> Option<(Vec<Vector3>, PointCloud)> {
    let pts = super::sample::all_positions(geometry);
    if pts.is_empty() {
        return None;
    }
    let attrs = geometry
        .points
        .as_ref()
        .filter(|_| geometry.mesh.is_none() && geometry.curves.is_none())
        .map(|p| p.attributes.clone())
        .unwrap_or_default();
    Some((
        pts.clone(),
        PointCloud {
            positions: pts.into(),
            attributes: attrs,
        },
    ))
}

fn keep(cloud: &PointCloud, kept: &[usize]) -> Geometry {
    Geometry::from_points(PointCloud {
        positions: kept.iter().map(|&i| cloud.positions[i]).collect(),
        attributes: cloud
            .attributes
            .iter()
            .map(|(k, c)| (k.clone(), c.gather(kept)))
            .collect(),
    })
}

/// Self Pruning: points taken in order of `priority` (highest first), each
/// kept only if no kept point is closer than the two radii together —
/// even, non-overlapping placements.
pub fn self_prune(geometry: &Geometry, radius: &Field, priority: &Field) -> Geometry {
    let Some((pts, c)) = cloud(geometry) else {
        return Geometry::default();
    };
    let ctx = PointContext(&c);
    let r: Vec<f32> = radius
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_float().max(0.0))
        .collect();
    let pr: Vec<f32> = priority
        .evaluate(&ctx)
        .iter()
        .map(|v| v.as_float())
        .collect();
    let mut order: Vec<usize> = (0..pts.len()).collect();
    order.sort_by(|&a, &b| {
        pr[b]
            .partial_cmp(&pr[a])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });
    let cell = r.iter().cloned().fold(1e-6f32, f32::max) * 2.0;
    let key = |p: Vector3| {
        [
            (p.x / cell).floor() as i64,
            (p.y / cell).floor() as i64,
            (p.z / cell).floor() as i64,
        ]
    };
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut kept = Vec::new();
    for i in order {
        let k = key(pts[i]);
        let mut clear = true;
        'look: for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    for &j in grid
                        .get(&[k[0] + dx, k[1] + dy, k[2] + dz])
                        .into_iter()
                        .flatten()
                    {
                        if pts[i].distance_to(pts[j]) < r[i] + r[j] {
                            clear = false;
                            break 'look;
                        }
                    }
                }
            }
        }
        if clear {
            grid.entry(k).or_default().push(i);
            kept.push(i);
        }
    }
    kept.sort();
    keep(&c, &kept)
}

/// Density Filter: the points whose `density` lies in `lower`…`upper`.
pub fn density_filter(geometry: &Geometry, density: &Field, lower: f32, upper: f32) -> Geometry {
    let Some((_, c)) = cloud(geometry) else {
        return Geometry::default();
    };
    let d = density.evaluate(&PointContext(&c));
    let kept: Vec<usize> = (0..c.positions.len())
        .filter(|&i| (lower..=upper).contains(&d[i].as_float()))
        .collect();
    keep(&c, &kept)
}

/// Whether `p` is inside a closed mesh, by counting crossings of a ray
/// along +X.
fn inside(p: Vector3, tris: &[[Vector3; 3]]) -> bool {
    let mut odd = false;
    for [a, b, c] in tris {
        let d = (b.y - a.y) * (c.z - a.z) - (c.y - a.y) * (b.z - a.z);
        if d.abs() < 1e-12 {
            continue;
        }
        let u = ((p.y - a.y) * (c.z - a.z) - (c.y - a.y) * (p.z - a.z)) / d;
        let w = ((b.y - a.y) * (p.z - a.z) - (p.y - a.y) * (b.z - a.z)) / d;
        if u >= 0.0 && w >= 0.0 && u + w <= 1.0 && a.x + (b.x - a.x) * u + (c.x - a.x) * w > p.x {
            odd = !odd;
        }
    }
    odd
}

/// Difference: the points not inside `other` (a closed mesh) and not
/// within `distance` of its surface — clearings round buildings, paths.
pub fn difference(geometry: &Geometry, other: &Geometry, distance: f32) -> Geometry {
    let Some((pts, c)) = cloud(geometry) else {
        return Geometry::default();
    };
    let tris: Vec<[Vector3; 3]> = other
        .realized_mesh()
        .map(|m| {
            m.triangle_corners()
                .iter()
                .map(|t| t.map(|k| m.positions[m.corner_verts[k] as usize]))
                .collect()
        })
        .unwrap_or_default();
    let near = if distance > 0.0 {
        let f = Field::proximity(
            other,
            super::sample::ProximityTarget::Faces,
            Field::Position,
            super::sample::ProximityOutput::Distance,
        );
        f.evaluate(&PointContext(&c))
            .iter()
            .map(|v| v.as_float() < distance)
            .collect()
    } else {
        vec![false; pts.len()]
    };
    let kept: Vec<usize> = (0..pts.len())
        .filter(|&i| !near[i] && !inside(pts[i], &tris))
        .collect();
    keep(&c, &kept)
}

/// A random index per element, chosen with the given `weights` — the
/// mesh a Static Mesh Spawner puts on each point.
pub fn weighted_index(weights: &[f32], seed: u32) -> Field {
    let total: f32 = weights.iter().map(|w| w.max(0.0)).sum::<f32>().max(1e-9);
    let r = Field::random_float(0.0, 1.0, seed);
    // Index = how many cumulative shares the draw is past.
    let mut acc = 0.0;
    let mut index = Field::from(0);
    for w in &weights[..weights.len().saturating_sub(1)] {
        acc += w.max(0.0) / total;
        index = Field::binary(
            Binary::Add,
            index,
            Field::switch(
                Field::compare(Compare::GreaterEqual, r.clone(), Field::from(acc)),
                Field::from(1),
                Field::from(0),
            ),
        );
    }
    index
}
