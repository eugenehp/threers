//! Terrain, as Gaea, World Machine and World Creator build it: heights
//! shaped by ridged noise, then weathered — thermal erosion (slopes past
//! their angle of repose slump) and hydraulic erosion (water droplets
//! carving channels and dropping silt) — and cut into terraces.
//!
//! These work on a mesh's points along Y, its edges as the ground's
//! connections, so any surface can weather — a grid is the usual one.
//! Erosion leaves `flow` (how much water passed each point) and `deposit`
//! (silt left, negative where cut) as point attributes, for masks and
//! colour.

use super::field::{hash01, Field, MeshContext};
use super::geometry::{Column, Domain, Geometry};
use crate::math::Vector3;

/// Each point's neighbours along the mesh's edges.
fn neighbours(m: &super::geometry::Mesh) -> Vec<Vec<usize>> {
    let mut n = vec![Vec::new(); m.positions.len()];
    for e in m.edges() {
        n[e[0] as usize].push(e[1] as usize);
        n[e[1] as usize].push(e[0] as usize);
    }
    n
}

fn horizontal(a: Vector3, b: Vector3) -> f32 {
    ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt().max(1e-6)
}

/// Thermal erosion: `iterations` rounds in which, wherever the ground
/// between two neighbours is steeper than `talus` radians, `strength` of
/// the excess moves downhill — screes and rounded ridges.
pub fn thermal_erosion(
    geometry: &Geometry,
    iterations: u32,
    talus: f32,
    strength: f32,
    mask: &Field,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &mut g.mesh else {
        return g;
    };
    let w: Vec<f32> = mask
        .evaluate(&MeshContext {
            mesh: m,
            domain: Domain::Point,
        })
        .iter()
        .map(|v| v.as_float().clamp(0.0, 1.0))
        .collect();
    let nb = neighbours(m);
    let tan = talus.tan();
    let original: Vec<f32> = m.positions.iter().map(|p| p.y).collect();
    for _ in 0..iterations.min(2000) {
        let mut delta = vec![0.0f32; m.positions.len()];
        for (i, ns) in nb.iter().enumerate() {
            for &j in ns {
                if j < i {
                    continue;
                }
                let (pi, pj) = (m.positions[i], m.positions[j]);
                let limit = tan * horizontal(pi, pj);
                let diff = pi.y - pj.y;
                if diff.abs() > limit {
                    let (hi, lo) = if diff > 0.0 { (i, j) } else { (j, i) };
                    let amount =
                        (diff.abs() - limit) * 0.5 * strength * w[hi].min(w[lo]).max(w[hi] * 0.5);
                    delta[hi] -= amount / nb[hi].len().max(1) as f32;
                    delta[lo] += amount / nb[lo].len().max(1) as f32;
                }
            }
        }
        for (p, d) in m.positions.iter_mut().zip(delta) {
            p.y += d;
        }
    }
    let deposit: Vec<f32> = m
        .positions
        .iter()
        .zip(&original)
        .map(|(p, o)| p.y - o)
        .collect();
    m.point_attributes
        .insert("deposit".into(), Column::Float(deposit.into()));
    g
}

/// A regular grid of points over XZ, as a heightfield: the point at each
/// (column, row), and the spacing.
struct Grid {
    nx: usize,
    nz: usize,
    point: Vec<usize>,
    cell: f32,
}

fn as_grid(m: &super::geometry::Mesh) -> Option<Grid> {
    let n = m.positions.len();
    if n < 9 {
        return None;
    }
    let mut xs: Vec<f32> = m.positions.iter().map(|p| p.x).collect();
    let mut zs: Vec<f32> = m.positions.iter().map(|p| p.z).collect();
    let uniq = |v: &mut Vec<f32>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    };
    uniq(&mut xs);
    uniq(&mut zs);
    let (nx, nz) = (xs.len(), zs.len());
    if nx * nz != n || nx < 3 || nz < 3 {
        return None;
    }
    let cell = xs[1] - xs[0];
    let even = |v: &[f32]| {
        v.windows(2)
            .all(|w| ((w[1] - w[0]) - cell).abs() < 1e-4 * cell.max(1e-6))
    };
    if cell <= 0.0 || !even(&xs) || !even(&zs) {
        return None;
    }
    let mut point = vec![usize::MAX; n];
    for (i, p) in m.positions.iter().enumerate() {
        let (cx, cz) = (
            ((p.x - xs[0]) / cell).round() as usize,
            ((p.z - zs[0]) / cell).round() as usize,
        );
        if cx >= nx || cz >= nz || point[cz * nx + cx] != usize::MAX {
            return None;
        }
        point[cz * nx + cx] = i;
    }
    Some(Grid {
        nx,
        nz,
        point,
        cell,
    })
}

/// Droplet erosion on a heightfield (Hans Theobald Beyer's method, as
/// Gaea-style tools use it): each droplet moves continuously across the
/// cells, its height and slope read bilinearly, turning with some inertia;
/// it erodes over a brush `radius` cells wide and lays silt bilinearly
/// into the cell it leaves, so sediment travels from cell to cell.
fn grid_erosion(
    m: &mut super::geometry::Mesh,
    grid: &Grid,
    droplets: u32,
    erosion: f32,
    deposition: f32,
    evaporation: f32,
    seed: u32,
) -> Vec<f32> {
    let (nx, nz) = (grid.nx, grid.nz);
    let mut h: Vec<f32> = grid
        .point
        .iter()
        .map(|&i| m.positions[i].y / grid.cell)
        .collect();
    let mut flow = vec![0.0f32; nx * nz];
    let radius = 2.5f32;
    // The brush: cells within the radius, weighted by closeness.
    let r = radius.ceil() as i64;
    let mut brush: Vec<(i64, i64, f32)> = Vec::new();
    for dz in -r..=r {
        for dx in -r..=r {
            let d = ((dx * dx + dz * dz) as f32).sqrt();
            if d < radius {
                brush.push((dx, dz, 1.0 - d / radius));
            }
        }
    }
    let total: f32 = brush.iter().map(|b| b.2).sum();
    let height_grad = |h: &Vec<f32>, x: f32, z: f32| -> (f32, f32, f32) {
        let (ix, iz) = (x.floor() as usize, z.floor() as usize);
        let (u, v) = (x - ix as f32, z - iz as f32);
        let at = |a: usize, b: usize| h[b.min(nz - 1) * nx + a.min(nx - 1)];
        let (h00, h10, h01, h11) = (
            at(ix, iz),
            at(ix + 1, iz),
            at(ix, iz + 1),
            at(ix + 1, iz + 1),
        );
        let gx = (h10 - h00) * (1.0 - v) + (h11 - h01) * v;
        let gz = (h01 - h00) * (1.0 - u) + (h11 - h10) * u;
        let height =
            h00 * (1.0 - u) * (1.0 - v) + h10 * u * (1.0 - v) + h01 * (1.0 - u) * v + h11 * u * v;
        (height, gx, gz)
    };
    let (inertia, capacity_k, min_capacity, gravity) = (0.05f32, 4.0f32, 0.01f32, 4.0f32);
    for drop in 0..droplets.min(2_000_000) {
        let mut x = hash01(drop, seed, 0) * (nx - 1) as f32;
        let mut z = hash01(drop, seed, 1) * (nz - 1) as f32;
        let (mut dx, mut dz) = (0.0f32, 0.0f32);
        let (mut speed, mut water, mut sediment) = (1.0f32, 1.0f32, 0.0f32);
        for _ in 0..64 {
            let (ix, iz) = (x.floor() as usize, z.floor() as usize);
            let (u, v) = (x - ix as f32, z - iz as f32);
            let (height, gx, gz) = height_grad(&h, x, z);
            flow[iz * nx + ix] += water;
            dx = dx * inertia - gx * (1.0 - inertia);
            dz = dz * inertia - gz * (1.0 - inertia);
            let len = (dx * dx + dz * dz).sqrt();
            if len < 1e-9 {
                break;
            }
            dx /= len;
            dz /= len;
            x += dx;
            z += dz;
            if x < 0.0 || z < 0.0 || x >= (nx - 1) as f32 || z >= (nz - 1) as f32 {
                break;
            }
            let (new_height, _, _) = height_grad(&h, x, z);
            let dh = new_height - height;
            let capacity = (-dh * speed * water * capacity_k).max(min_capacity);
            if sediment > capacity || dh > 0.0 {
                // Silt into the four corners of the cell left.
                let amount = if dh > 0.0 {
                    dh.min(sediment)
                } else {
                    (sediment - capacity) * deposition
                };
                sediment -= amount;
                let k = iz * nx + ix;
                h[k] += amount * (1.0 - u) * (1.0 - v);
                h[k + 1] += amount * u * (1.0 - v);
                h[k + nx] += amount * (1.0 - u) * v;
                h[k + nx + 1] += amount * u * v;
            } else {
                // Cut over the brush, never deeper than the drop fell.
                let amount = ((capacity - sediment) * erosion).min(-dh);
                for &(bx, bz, w) in &brush {
                    let (cx, cz) = (ix as i64 + bx, iz as i64 + bz);
                    if cx < 0 || cz < 0 || cx >= nx as i64 || cz >= nz as i64 {
                        continue;
                    }
                    let k = cz as usize * nx + cx as usize;
                    let take = (amount * w / total).min(h[k] - (height - 1.0));
                    h[k] -= take.max(0.0);
                    sediment += take.max(0.0);
                }
            }
            speed = (speed * speed + dh * gravity).max(0.0).sqrt();
            water *= 1.0 - evaporation;
        }
    }
    for (k, &i) in grid.point.iter().enumerate() {
        m.positions[i].y = h[k] * grid.cell;
    }
    let mut out = vec![0.0; m.positions.len()];
    for (k, &i) in grid.point.iter().enumerate() {
        out[i] = flow[k];
    }
    out
}

/// Hydraulic erosion: `droplets` drops of rain running downhill, picking
/// up soil while they are fast and carry less than they could (`erosion`),
/// dropping it where they slow (`deposition`), drying as they go
/// (`evaporation`) — channels cut, valleys silted.
///
/// On a regular grid (Mesh Grid, raised) this is heightfield erosion: the
/// droplets move continuously across the cells and sediment travels
/// between them. On any other mesh the droplets run from point to point
/// along its edges.
pub fn hydraulic_erosion(
    geometry: &Geometry,
    droplets: u32,
    erosion: f32,
    deposition: f32,
    evaporation: f32,
    seed: u32,
) -> Geometry {
    let mut g = geometry.clone();
    let Some(m) = &mut g.mesh else {
        return g;
    };
    if let Some(grid) = as_grid(m) {
        let original: Vec<f32> = m.positions.iter().map(|p| p.y).collect();
        let flow = grid_erosion(m, &grid, droplets, erosion, deposition, evaporation, seed);
        let most = flow.iter().cloned().fold(0.0f32, f32::max).max(1e-6);
        let deposit: Vec<f32> = m
            .positions
            .iter()
            .zip(&original)
            .map(|(p, o)| p.y - o)
            .collect();
        m.point_attributes.insert(
            "flow".into(),
            Column::Float(flow.iter().map(|f| (f / most).sqrt()).collect()),
        );
        m.point_attributes
            .insert("deposit".into(), Column::Float(deposit.into()));
        return g;
    }
    let nb = neighbours(m);
    let n = m.positions.len();
    if n == 0 {
        return g;
    }
    let original: Vec<f32> = m.positions.iter().map(|p| p.y).collect();
    let mut flow = vec![0.0f32; n];
    // A step's length scales the carrying capacity: the mean edge.
    let mean_edge = {
        let e = m.edges();
        e.iter()
            .map(|e| m.positions[e[0] as usize].distance_to(m.positions[e[1] as usize]))
            .sum::<f32>()
            / e.len().max(1) as f32
    };
    // Soil taken or laid at a point is spread over it and its neighbours
    // (half there, half shared out) — a brush, as droplet erosion uses, so
    // channels are smooth rather than one-point pits.
    let brush = |ys: &mut Vec<Vector3>, at: usize, amount: f32| {
        ys[at].y += amount * 0.5;
        let k = nb[at].len().max(1) as f32;
        for &j in &nb[at] {
            ys[j].y += amount * 0.5 / k;
        }
    };
    for drop in 0..droplets.min(1_000_000) {
        let mut at = (hash01(drop, seed, 0) * n as f32) as usize % n;
        let (mut water, mut speed, mut sediment) = (1.0f32, 1.0f32, 0.0f32);
        for _ in 0..64 {
            flow[at] += water;
            // The steepest way down.
            let here = m.positions[at];
            let next = nb[at]
                .iter()
                .map(|&j| {
                    (
                        j,
                        (here.y - m.positions[j].y) / horizontal(here, m.positions[j]),
                    )
                })
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let Some((j, slope)) = next else {
                break;
            };
            if slope <= 0.0 {
                // A pit: everything carried is left here.
                brush(&mut m.positions, at, sediment);
                break;
            }
            speed = (speed * speed + slope * 4.0).sqrt().min(8.0);
            let capacity = slope.min(2.0) * speed * water * mean_edge;
            if sediment > capacity {
                let drop_amount = (sediment - capacity) * deposition;
                sediment -= drop_amount;
                brush(&mut m.positions, at, drop_amount);
            } else {
                // Never cut below the next point: no new pits.
                let cut = ((capacity - sediment) * erosion).min((here.y - m.positions[j].y) * 0.5);
                sediment += cut;
                brush(&mut m.positions, at, -cut);
            }
            water *= 1.0 - evaporation;
            if water < 0.01 {
                brush(&mut m.positions, j, sediment);
                break;
            }
            at = j;
        }
    }
    let deposit: Vec<f32> = m
        .positions
        .iter()
        .zip(&original)
        .map(|(p, o)| p.y - o)
        .collect();
    let most = flow.iter().cloned().fold(0.0f32, f32::max).max(1e-6);
    m.point_attributes.insert(
        "flow".into(),
        Column::Float(flow.iter().map(|f| (f / most).sqrt()).collect()),
    );
    m.point_attributes
        .insert("deposit".into(), Column::Float(deposit.into()));
    g
}

/// Terrace: heights snapped into `steps` flat shelves per unit, the risers
/// between them `smoothness` soft (0 cliffs, 1 the original slope).
pub fn terrace(geometry: &Geometry, steps: f32, smoothness: f32, mask: &Field) -> Geometry {
    let k = steps.max(1e-3);
    let s = smoothness.clamp(0.0, 1.0);
    super::deform::deform(geometry, mask, &|p, w| {
        let x = p.y * k;
        let f = x - x.floor();
        // A smoothstep riser of width `s` at the end of each shelf.
        let t = if s > 0.0 {
            ((f - (1.0 - s)) / s).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let shelf = (x.floor() + t * t * (3.0 - 2.0 * t)) / k;
        Vector3::new(p.x, p.y + (shelf - p.y) * w, p.z)
    })
}
