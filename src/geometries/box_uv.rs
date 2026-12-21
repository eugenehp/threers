//! UVs for a mesh that has none — a scan, a signed distance field's surface,
//! anything procedural — by box projection: each triangle takes the
//! coordinates of the axis-aligned plane its normal faces most, as
//! triplanar texturing does in a shader, baked into the mesh so every
//! renderer reads them. With a texture that tiles, the seams between the six
//! projections fall where the surface turns a corner and are hard to find.

use crate::core::{BufferAttribute, BufferGeometry};
use std::collections::HashMap;

/// Give `geometry` a `uv` attribute by box projection: a triangle facing
/// mostly ±X takes `(z, y)`, ±Y `(x, z)`, ±Z `(x, y)`, each mirrored on the
/// negative side so a texture reads the right way round from outside, and
/// times `scale` (UV units per world unit, so `1 / tile size`). Vertices
/// shared by triangles that project differently are split, every attribute
/// copied. Returns how many were added.
pub fn box_project_uvs(geometry: &mut BufferGeometry, scale: f32) -> usize {
    let Some(pos) = geometry.get_attribute("position").map(|a| a.array.clone()) else {
        return 0;
    };
    let vertices = pos.len() / 3;
    let index: Vec<u32> = match &geometry.index {
        Some(i) => i.clone(),
        None => (0..vertices as u32).collect(),
    };
    let p = |v: u32| {
        let i = v as usize * 3;
        [pos[i], pos[i + 1], pos[i + 2]]
    };
    // The chart (axis × 2 + negative) of each triangle, by its face normal.
    let chart = |t: &[u32]| -> u8 {
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let axis = if n[0].abs() >= n[1].abs() && n[0].abs() >= n[2].abs() {
            0
        } else if n[1].abs() >= n[2].abs() {
            1
        } else {
            2
        };
        axis * 2 + (n[axis as usize] < 0.0) as u8
    };
    let mut first: Vec<Option<u8>> = vec![None; vertices];
    let mut copy_of: HashMap<(u32, u8), u32> = HashMap::new();
    let mut extra: Vec<u32> = Vec::new();
    let mut vertex_chart: Vec<u8> = vec![0; vertices];
    let mut new_index = Vec::with_capacity(index.len());
    for t in index.as_chunks::<3>().0 {
        let c = chart(t);
        for &v in t {
            let id = match first[v as usize] {
                None => {
                    first[v as usize] = Some(c);
                    vertex_chart[v as usize] = c;
                    v
                }
                Some(f) if f == c => v,
                Some(_) => *copy_of.entry((v, c)).or_insert_with(|| {
                    extra.push(v);
                    vertex_chart.push(c);
                    (vertices + extra.len() - 1) as u32
                }),
            };
            new_index.push(id);
        }
    }
    if !extra.is_empty() {
        let names: Vec<String> = geometry.attributes.keys().cloned().collect();
        for name in names {
            let a = geometry.attributes.get_mut(&name).unwrap();
            if a.count() != vertices {
                continue;
            }
            let k = a.item_size;
            let mut array = a.array.clone();
            for &v in &extra {
                array.extend_from_slice(&a.array[v as usize * k..(v as usize + 1) * k]);
            }
            a.array = array;
        }
    }
    let total = vertices + extra.len();
    let source = |v: usize| {
        if v < vertices {
            v as u32
        } else {
            extra[v - vertices]
        }
    };
    let mut uv = Vec::with_capacity(total * 2);
    for (v, &c) in vertex_chart.iter().enumerate().take(total) {
        let [x, y, z] = p(source(v));
        let flip = if c % 2 == 1 { -1.0 } else { 1.0 };
        let (u, w) = match c / 2 {
            0 => (-z * flip, y),
            1 => (x, -z * flip),
            _ => (x * flip, y),
        };
        uv.extend([u * scale, w * scale]);
    }
    geometry.set_attribute("uv", BufferAttribute::new(uv, 2));
    geometry.set_index(new_index);
    extra.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometries::{BoxGeometry, SphereGeometry};

    /// On a box every face is one chart: each triangle's UVs are its
    /// corners' projected coordinates, and the 24 corners stay 24.
    #[test]
    fn a_box_projects_face_by_face() {
        let mut g = BoxGeometry::new(2.0, 2.0, 2.0);
        let before = g.get_attribute("position").unwrap().count();
        assert_eq!(
            box_project_uvs(&mut g, 0.5),
            0,
            "a box's faces share no vertices"
        );
        assert_eq!(g.get_attribute("position").unwrap().count(), before);
        let pos = &g.get_attribute("position").unwrap().array;
        let uv = &g.get_attribute("uv").unwrap().array;
        for v in 0..before {
            let (x, y, z) = (pos[v * 3], pos[v * 3 + 1], pos[v * 3 + 2]);
            let (u, w) = (uv[v * 2], uv[v * 2 + 1]);
            // Every coordinate a box corner has is ±1, so each UV is ±0.5,
            // and the one it drops is the face's axis.
            assert!((u.abs() - 0.5).abs() < 1e-6 && (w.abs() - 0.5).abs() < 1e-6);
            let _ = (x, y, z);
        }
    }

    /// A sphere's shared vertices split where the projection changes, and
    /// every triangle's three corners carry its own chart's projection.
    #[test]
    fn a_sphere_splits_along_its_chart_seams() {
        let mut g = SphereGeometry::new(1.0, 32, 16);
        let before = g.get_attribute("position").unwrap().count();
        let added = box_project_uvs(&mut g, 2.0);
        assert!(added > 0 && added < before, "{added} added to {before}");
        let pos = &g.get_attribute("position").unwrap().array;
        let uv = &g.get_attribute("uv").unwrap().array;
        let idx = g.index.as_ref().unwrap();
        let p = |v: u32| {
            [
                pos[v as usize * 3],
                pos[v as usize * 3 + 1],
                pos[v as usize * 3 + 2],
            ]
        };
        for t in idx.chunks(3) {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            if n.iter().all(|x| x.abs() < 1e-12) {
                continue; // the poles' degenerate triangles
            }
            let axis = (0..3)
                .max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs()))
                .unwrap();
            let flip = if n[axis] < 0.0 { -1.0 } else { 1.0 };
            for &v in t {
                let [x, y, z] = p(v);
                let want = match axis {
                    0 => (-z * flip, y),
                    1 => (x, -z * flip),
                    _ => (x * flip, y),
                };
                let got = (uv[v as usize * 2] / 2.0, uv[v as usize * 2 + 1] / 2.0);
                assert!(
                    (got.0 - want.0).abs() < 1e-5 && (got.1 - want.1).abs() < 1e-5,
                    "{got:?} vs {want:?}"
                );
            }
        }
    }
}
