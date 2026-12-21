//! UV unwrapping and packing, as Blender's UV Unwrap and Pack UV Islands
//! nodes: fields on the face-corner domain, stored with Store Named
//! Attribute (`uv` for rendering).
//!
//! Unwrapping cuts the selected faces into islands along the seam edges,
//! flattens each by least-squares conformal maps (LSCM, Lévy et al. 2002 —
//! angles kept as nearly as a flat map can, two points pinned), scales each
//! island to its surface area so texels come out even, and packs them
//! into the unit square.

use std::collections::HashMap;

use super::geometry::Mesh;
use crate::math::Vector3;

fn find(p: &mut [usize], mut i: usize) -> usize {
    while p[i] != i {
        p[i] = p[p[i]];
        i = p[i];
    }
    i
}

fn unite(p: &mut [usize], a: usize, b: usize) {
    let (a, b) = (find(p, a), find(p, b));
    if a != b {
        p[a.max(b)] = a.min(b);
    }
}

/// For each face edge, the corners at its two ends in each face that has
/// it: `(face, corner at a, corner at b)`, keyed by the edge (a < b).
fn edge_uses(m: &Mesh) -> HashMap<[u32; 2], Vec<(usize, usize, usize)>> {
    let mut uses: HashMap<[u32; 2], Vec<(usize, usize, usize)>> = HashMap::new();
    for f in 0..m.faces_len() {
        let r = m.corner_range(f);
        let n = r.len();
        for i in 0..n {
            let (c0, c1) = (r.start + i, r.start + (i + 1) % n);
            let (a, b) = (m.corner_verts[c0], m.corner_verts[c1]);
            let (ca, cb) = if a < b { (c0, c1) } else { (c1, c0) };
            uses.entry([a.min(b), a.max(b)])
                .or_default()
                .push((f, ca, cb));
        }
    }
    uses
}

/// Islands of the selected faces, cut along the seams: each face's island,
/// and each corner's vertex within its island (corners joined across the
/// uncut edges between selected faces).
fn islands(
    m: &Mesh,
    selected: &[bool],
    seam: &dyn Fn([u32; 2]) -> bool,
) -> (Vec<usize>, Vec<usize>) {
    let mut face_p: Vec<usize> = (0..m.faces_len()).collect();
    let mut corner_p: Vec<usize> = (0..m.corner_verts.len()).collect();
    for (e, list) in edge_uses(m) {
        if seam(e) {
            continue;
        }
        let list: Vec<_> = list.into_iter().filter(|u| selected[u.0]).collect();
        // Only a manifold edge joins: more than two faces cut it.
        if list.len() == 2 {
            unite(&mut face_p, list[0].0, list[1].0);
            unite(&mut corner_p, list[0].1, list[1].1);
            unite(&mut corner_p, list[0].2, list[1].2);
        }
    }
    let face_island = (0..m.faces_len()).map(|f| find(&mut face_p, f)).collect();
    let corner_vertex = (0..m.corner_verts.len())
        .map(|c| find(&mut corner_p, c))
        .collect();
    (face_island, corner_vertex)
}

/// A sparse least-squares problem `min |A x − b|²`, solved by CGLS
/// (conjugate gradients on the normal equations, without forming them).
struct LeastSquares {
    rows: Vec<Vec<(usize, f64)>>,
    rhs: Vec<f64>,
    unknowns: usize,
}

impl LeastSquares {
    fn solve(&self, iterations: usize) -> Vec<f64> {
        let n = self.unknowns;
        let mul = |x: &[f64]| -> Vec<f64> {
            self.rows
                .iter()
                .map(|r| r.iter().map(|&(j, a)| a * x[j]).sum())
                .collect()
        };
        let mul_t = |y: &[f64]| -> Vec<f64> {
            let mut out = vec![0.0; n];
            for (r, &yi) in self.rows.iter().zip(y) {
                for &(j, a) in r {
                    out[j] += a * yi;
                }
            }
            out
        };
        let mut x = vec![0.0; n];
        let mut r: Vec<f64> = self.rhs.clone();
        let mut s = mul_t(&r);
        let mut p = s.clone();
        let mut gamma: f64 = s.iter().map(|v| v * v).sum();
        let start = gamma;
        for _ in 0..iterations {
            if gamma <= start * 1e-24 || gamma == 0.0 {
                break;
            }
            let q = mul(&p);
            let qq: f64 = q.iter().map(|v| v * v).sum();
            if qq == 0.0 {
                break;
            }
            let alpha = gamma / qq;
            for j in 0..n {
                x[j] += alpha * p[j];
            }
            for i in 0..r.len() {
                r[i] -= alpha * q[i];
            }
            s = mul_t(&r);
            let next: f64 = s.iter().map(|v| v * v).sum();
            let beta = next / gamma;
            gamma = next;
            for j in 0..n {
                p[j] = s[j] + beta * p[j];
            }
        }
        x
    }
}

/// One island flattened by LSCM: `tris` are its triangles as island
/// vertex indices with 3D positions `pos`; the result is a UV per vertex.
fn lscm(pos: &[Vector3], tris: &[[usize; 3]]) -> Vec<[f64; 2]> {
    let n = pos.len();
    if n < 3 || tris.is_empty() {
        return vec![[0.0, 0.0]; n];
    }
    // Pins: two points far apart (the farthest from the first, then the
    // farthest from that).
    let far = |from: usize| {
        (0..n)
            .max_by(|&a, &b| {
                pos[a]
                    .distance_to(pos[from])
                    .total_cmp(&pos[b].distance_to(pos[from]))
            })
            .unwrap()
    };
    let p0 = far(0);
    let p1 = far(p0);
    if p0 == p1 {
        return vec![[0.0, 0.0]; n];
    }
    let pin_uv = [(p0, [0.0, 0.0]), (p1, [1.0, 0.0])];
    // Free vertices numbered 0..: u at 2k, v at 2k+1.
    let mut free = vec![usize::MAX; n];
    let mut count = 0;
    for (v, slot) in free.iter_mut().enumerate().take(n) {
        if v != p0 && v != p1 {
            *slot = count;
            count += 1;
        }
    }
    let pinned = |v: usize| pin_uv.iter().find(|p| p.0 == v).map(|p| p.1);
    let mut ls = LeastSquares {
        rows: Vec::new(),
        rhs: Vec::new(),
        unknowns: 2 * count,
    };
    for t in tris {
        let (a, b, c) = (pos[t[0]], pos[t[1]], pos[t[2]]);
        let e1 = b - a;
        let nrm = e1.cross(c - a);
        let area2 = nrm.length() as f64;
        if area2 < 1e-14 || e1.length() < 1e-12 {
            continue;
        }
        // The triangle in its own plane.
        let x = e1.normalize();
        let y = nrm.normalize().cross(x);
        let q = [
            (0.0f64, 0.0f64),
            (e1.length() as f64, 0.0),
            ((c - a).dot(x) as f64, (c - a).dot(y) as f64),
        ];
        let s = 1.0 / area2.sqrt();
        // W_j = (x_l − x_k) + i (y_l − y_k) for (j, k, l) cyclic.
        let w: Vec<(f64, f64)> = (0..3)
            .map(|j| {
                let (k, l) = ((j + 1) % 3, (j + 2) % 3);
                ((q[l].0 - q[k].0) * s, (q[l].1 - q[k].1) * s)
            })
            .collect();
        // Real row: Σ wr u − wi v; imaginary row: Σ wi u + wr v.
        for imag in [false, true] {
            let mut row = Vec::new();
            let mut rhs = 0.0;
            for j in 0..3 {
                let (wr, wi) = w[j];
                let (cu, cv) = if imag { (wi, wr) } else { (wr, -wi) };
                let v = t[j];
                match pinned(v) {
                    Some([pu, pv]) => rhs -= cu * pu + cv * pv,
                    None => {
                        row.push((2 * free[v], cu));
                        row.push((2 * free[v] + 1, cv));
                    }
                }
            }
            ls.rows.push(row);
            ls.rhs.push(rhs);
        }
    }
    let x = ls.solve((4 * count).clamp(200, 20_000));
    (0..n)
        .map(|v| match pinned(v) {
            Some(p) => p,
            None => [x[2 * free[v]], x[2 * free[v] + 1]],
        })
        .collect()
}

/// An island's UVs: the corners it covers and a UV for each.
struct Island {
    corners: Vec<usize>,
    uv: Vec<[f64; 2]>,
}

/// UV Unwrap: a UV per face corner — the selected faces cut along `seam`
/// edges into islands, each flattened by LSCM and scaled to its surface
/// area, packed into the unit square `margin` apart. Corners of faces not
/// selected get (0, 0).
pub fn unwrap(
    m: &Mesh,
    selected: &[bool],
    seam: &dyn Fn([u32; 2]) -> bool,
    margin: f32,
) -> Vec<Vector3> {
    let (face_island, corner_vertex) = islands(m, selected, seam);
    let mut by_island: HashMap<usize, Vec<usize>> = HashMap::new();
    for f in (0..m.faces_len()).filter(|&f| selected[f]) {
        by_island.entry(face_island[f]).or_default().push(f);
    }
    let mut keys: Vec<usize> = by_island.keys().copied().collect();
    keys.sort();
    let mut out_islands = Vec::new();
    for key in keys {
        let faces = &by_island[&key];
        // Island vertices: one per joined corner group.
        let mut index: HashMap<usize, usize> = HashMap::new();
        let mut pos = Vec::new();
        let mut corners = Vec::new();
        let mut tris = Vec::new();
        let mut area3 = 0.0f64;
        for &f in faces {
            let r = m.corner_range(f);
            let local: Vec<usize> = r
                .clone()
                .map(|c| {
                    corners.push(c);
                    *index.entry(corner_vertex[c]).or_insert_with(|| {
                        pos.push(m.positions[m.corner_verts[c] as usize]);
                        pos.len() - 1
                    })
                })
                .collect();
            for i in 1..local.len().saturating_sub(1) {
                let t = [local[0], local[i], local[i + 1]];
                area3 += 0.5
                    * (pos[t[1]] - pos[t[0]])
                        .cross(pos[t[2]] - pos[t[0]])
                        .length() as f64;
                tris.push(t);
            }
        }
        let mut uv = lscm(&pos, &tris);
        // The right way round: mapped triangles keep their winding.
        let signed: f64 = tris
            .iter()
            .map(|t| {
                let (a, b, c) = (uv[t[0]], uv[t[1]], uv[t[2]]);
                (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])
            })
            .sum();
        if signed < 0.0 {
            for p in &mut uv {
                p[0] = -p[0];
            }
        }
        // Scaled to the island's surface area, so islands share a density.
        let area_uv = signed.abs() * 0.5;
        if area_uv > 0.0 {
            let k = (area3 / area_uv).sqrt();
            for p in &mut uv {
                p[0] *= k;
                p[1] *= k;
            }
        }
        let corner_uv = corners
            .iter()
            .map(|&c| uv[index[&corner_vertex[c]]])
            .collect();
        out_islands.push(Island {
            corners,
            uv: corner_uv,
        });
    }
    let mut out = vec![Vector3::ZERO; m.corner_verts.len()];
    pack(&mut out_islands, margin as f64, true);
    for island in &out_islands {
        for (c, p) in island.corners.iter().zip(&island.uv) {
            out[*c] = Vector3::new(p[0] as f32, p[1] as f32, 0.0);
        }
    }
    out
}

/// Islands laid out in the unit square: each turned to its smallest box
/// (when `rotate`), shelves of boxes tallest first, the whole scaled to fit
/// with `margin` around every island.
fn pack(islands: &mut [Island], margin: f64, rotate: bool) {
    if islands.is_empty() {
        return;
    }
    let bbox = |uv: &[[f64; 2]]| {
        uv.iter()
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
                [
                    b[0].min(p[0]),
                    b[1].min(p[1]),
                    b[2].max(p[0]),
                    b[3].max(p[1]),
                ]
            })
    };
    for island in islands.iter_mut() {
        if rotate {
            let mut best = (f64::MAX, 0.0f64);
            for step in 0..18 {
                let a = (step as f64) * std::f64::consts::FRAC_PI_2 / 18.0;
                let (s, c) = a.sin_cos();
                let turned: Vec<[f64; 2]> = island
                    .uv
                    .iter()
                    .map(|p| [p[0] * c - p[1] * s, p[0] * s + p[1] * c])
                    .collect();
                let b = bbox(&turned);
                let area = (b[2] - b[0]) * (b[3] - b[1]);
                if area < best.0 - 1e-12 {
                    best = (area, a);
                }
            }
            let (s, c) = best.1.sin_cos();
            for p in &mut island.uv {
                *p = [p[0] * c - p[1] * s, p[0] * s + p[1] * c];
            }
            // Taller than wide stood on its side, for the shelves.
            let b = bbox(&island.uv);
            if b[3] - b[1] > b[2] - b[0] {
                for p in &mut island.uv {
                    *p = [-p[1], p[0]];
                }
            }
        }
        let b = bbox(&island.uv);
        for p in &mut island.uv {
            p[0] -= b[0];
            p[1] -= b[1];
        }
    }
    let sizes: Vec<[f64; 2]> = islands
        .iter()
        .map(|i| {
            let b = bbox(&i.uv);
            [b[2], b[3]]
        })
        .collect();
    let total: f64 = sizes.iter().map(|s| s[0] * s[1]).sum::<f64>().max(1e-12);
    let pad = margin * total.sqrt();
    let mut order: Vec<usize> = (0..islands.len()).collect();
    order.sort_by(|&a, &b| sizes[b][1].total_cmp(&sizes[a][1]));
    // Shelves of a width tried at several multiples of √area; the most
    // square layout wins.
    let mut best: Option<(f64, Vec<[f64; 2]>)> = None;
    let widest = sizes.iter().map(|s| s[0]).fold(0.0, f64::max) + 2.0 * pad;
    for k in 0..12 {
        let width = (total.sqrt() * (1.0 + 0.1 * k as f64)).max(widest);
        let mut at = vec![[0.0, 0.0]; islands.len()];
        let (mut x, mut y, mut shelf) = (0.0f64, 0.0f64, 0.0f64);
        for &i in &order {
            let (w, h) = (sizes[i][0] + 2.0 * pad, sizes[i][1] + 2.0 * pad);
            if x + w > width + 1e-12 && x > 0.0 {
                y += shelf;
                x = 0.0;
                shelf = 0.0;
            }
            at[i] = [x + pad, y + pad];
            x += w;
            shelf = shelf.max(h);
        }
        let side = width.max(y + shelf);
        if best.as_ref().is_none_or(|b| side < b.0) {
            best = Some((side, at));
        }
    }
    let (side, at) = best.unwrap();
    for (island, o) in islands.iter_mut().zip(at) {
        for p in &mut island.uv {
            *p = [(p[0] + o[0]) / side, (p[1] + o[1]) / side];
        }
    }
}

/// Pack UV Islands: the islands of an existing UV map (faces joined where
/// their corners' UVs meet) packed afresh into the unit square, `margin`
/// apart, each turned to its smallest box when `rotate`.
pub fn pack_islands(
    m: &Mesh,
    uv: &[Vector3],
    selected: &[bool],
    margin: f32,
    rotate: bool,
) -> Vec<Vector3> {
    let mut face_p: Vec<usize> = (0..m.faces_len()).collect();
    for list in edge_uses(m).into_values() {
        for x in 0..list.len() {
            for y in x + 1..list.len() {
                let (a, b) = (list[x], list[y]);
                if selected[a.0]
                    && selected[b.0]
                    && uv[a.1].distance_to(uv[b.1]) < 1e-6
                    && uv[a.2].distance_to(uv[b.2]) < 1e-6
                {
                    unite(&mut face_p, a.0, b.0);
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for f in (0..m.faces_len()).filter(|&f| selected[f]) {
        groups.entry(find(&mut face_p, f)).or_default().push(f);
    }
    let mut keys: Vec<usize> = groups.keys().copied().collect();
    keys.sort();
    let mut islands: Vec<Island> = keys
        .iter()
        .map(|k| {
            let corners: Vec<usize> = groups[k].iter().flat_map(|&f| m.corner_range(f)).collect();
            let uv = corners
                .iter()
                .map(|&c| [uv[c].x as f64, uv[c].y as f64])
                .collect();
            Island { corners, uv }
        })
        .collect();
    pack(&mut islands, margin as f64, rotate);
    let mut out = uv.to_vec();
    for island in &islands {
        for (c, p) in island.corners.iter().zip(&island.uv) {
            out[*c] = Vector3::new(p[0] as f32, p[1] as f32, 0.0);
        }
    }
    out
}
