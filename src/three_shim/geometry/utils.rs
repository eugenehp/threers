//! The array work of three.js r165's geometry add-ons: `BufferGeometryUtils`
//! (merging, interleaving, the byte estimate), `LineGeometry`'s strip to
//! segments, `ParametricGeometries`' surfaces, and `ConvexHull`'s half-edge
//! links. The glue reads the typed arrays off the attributes and builds the
//! three.js objects from what comes back.

use std::collections::HashMap;
use std::f64::consts::PI;

// ---- ParametricGeometries ----

/// `ParametricGeometries.klein(u, v)`.
pub fn klein(u: f64, v: f64) -> [f64; 3] {
    let u = u * PI * 2.0;
    let v = v * 2.0 * PI;
    let (x, z);
    if u < PI {
        x = 3.0 * u.cos() * (1.0 + u.sin()) + (2.0 * (1.0 - u.cos() / 2.0)) * u.cos() * v.cos();
        z = -8.0 * u.sin() - 2.0 * (1.0 - u.cos() / 2.0) * u.sin() * v.cos();
    } else {
        x = 3.0 * u.cos() * (1.0 + u.sin()) + (2.0 * (1.0 - u.cos() / 2.0)) * (v + PI).cos();
        z = -8.0 * u.sin();
    }
    let y = -2.0 * (1.0 - u.cos() / 2.0) * v.sin();
    [x, y, z]
}

/// `ParametricGeometries.mobius(u, t)`.
pub fn mobius(u: f64, t: f64) -> [f64; 3] {
    let u = u - 0.5;
    let v = 2.0 * PI * t;
    let a = 2.0;
    [
        v.cos() * (a + u * (v / 2.0).cos()),
        v.sin() * (a + u * (v / 2.0).cos()),
        u * (v / 2.0).sin(),
    ]
}

/// `ParametricGeometries.plane(width, height)(u, v)`.
pub fn plane(width: f64, height: f64, u: f64, v: f64) -> [f64; 3] {
    [u * width, 0.0, v * height]
}

// ---- BufferGeometryUtils ----

/// One geometry's packed arrays for [`merge_geometries`].
pub struct MergePart {
    pub position: Vec<f32>,
    pub normal: Option<Vec<f32>>,
    pub uv: Option<Vec<f32>>,
    pub index: Option<Vec<f64>>,
}

/// The merged arrays: positions, normals, uvs and the index.
pub struct Merged {
    pub position: Vec<f32>,
    pub normal: Vec<f32>,
    pub uv: Vec<f32>,
    pub index: Vec<f64>,
}

/// The shim's `BufferGeometryUtils.mergeGeometries`: positions end to end,
/// normals and uvs alongside (zeros where a geometry has none), and one
/// index — each geometry's own, or its vertices in order — offset by the
/// vertices before it.
pub fn merge_geometries(parts: &[MergePart]) -> Merged {
    let mut out = Merged {
        position: Vec::new(),
        normal: Vec::new(),
        uv: Vec::new(),
        index: Vec::new(),
    };
    let mut offset = 0.0;
    for p in parts {
        let len = p.position.len();
        out.position.extend_from_slice(&p.position);
        let normal = p.normal.as_deref().unwrap_or(&[]);
        out.normal
            .extend((0..len).map(|i| normal.get(i).copied().unwrap_or(0.0)));
        let uv = p.uv.as_deref().unwrap_or(&[]);
        let uv_len = (len as f64 / 3.0 * 2.0).ceil() as usize;
        out.uv
            .extend((0..uv_len).map(|i| uv.get(i).copied().unwrap_or(0.0)));
        match &p.index {
            Some(idx) => out.index.extend(idx.iter().map(|i| i + offset)),
            None => out.index.extend((0..len / 3).map(|i| i as f64 + offset)),
        }
        offset += len as f64 / 3.0;
    }
    out
}

/// `mergeAttributes`' arrays, end to end.
pub fn concat(parts: &[Vec<f64>]) -> Vec<f64> {
    parts.concat()
}

/// three.js r165 `interleaveAttributes` over the attributes' packed
/// elements: one offset per attribute, then the stride, then the
/// interleaved buffer (as long as the attributes together).
pub fn interleave(parts: &[Vec<f64>], item_sizes: &[usize]) -> Vec<f64> {
    let stride: usize = item_sizes.iter().sum();
    let len: usize = parts.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(parts.len() + 1 + len);
    let mut offset = 0;
    for &s in item_sizes {
        out.push(offset as f64);
        offset += s;
    }
    out.push(stride as f64);
    let base = out.len();
    out.resize(base + len, 0.0);
    let mut offset = 0;
    for (part, &size) in parts.iter().zip(item_sizes) {
        if size == 0 {
            continue;
        }
        for (c, item) in part.chunks_exact(size).enumerate() {
            let at = base + c * stride + offset;
            if let Some(dst) = out.get_mut(at..at + size) {
                dst.copy_from_slice(item);
            }
        }
        offset += size;
    }
    out
}

/// three.js r165 `estimateBytesUsed`: each attribute's array, an
/// interleaved one counting only its own share (count × item size ×
/// element size), and the index's.
pub fn estimate_bytes(
    counts: &[f64],
    item_sizes: &[f64],
    element_bytes: &[f64],
    byte_lengths: &[f64],
    interleaved: &[u8],
    index_bytes: f64,
) -> f64 {
    let mut bytes = 0.0;
    for i in 0..counts.len() {
        bytes += if interleaved.get(i).copied().unwrap_or(0) != 0 {
            counts[i] * item_sizes[i] * element_bytes[i]
        } else {
            byte_lengths[i]
        };
    }
    bytes + index_bytes
}

// ---- LineGeometry ----

/// `LineGeometry.setPositions`: a strip of points as the segment pairs
/// `LineSegmentsGeometry` stores.
pub fn strip_to_segments(src: &[f32]) -> Vec<f32> {
    let n = src.len() / 3;
    let mut out = Vec::with_capacity(n.saturating_sub(1) * 6);
    for i in 1..n {
        out.extend_from_slice(&src[(i - 1) * 3..i * 3 + 3]);
    }
    out
}

// ---- ConvexHull ----

/// The half-edges of a hull's faces, given as `[n, v0 … vn-1]` per face:
/// five numbers an edge — its head vertex, its face, the next and previous
/// edges round the face, and its twin (the edge back the other way, -1
/// without one). A face's edges are consecutive, in its order.
pub fn half_edges(loops: &[u32]) -> Vec<i64> {
    let mut edges: Vec<[i64; 5]> = Vec::new();
    let mut by_ends: HashMap<(u32, u32), usize> = HashMap::new();
    let mut i = 0;
    let mut face = 0;
    while i < loops.len() {
        let n = loops[i] as usize;
        i += 1;
        let Some(verts) = loops.get(i..i + n) else {
            break;
        };
        let start = edges.len();
        for (k, &head) in verts.iter().enumerate() {
            let next = start + (k + 1) % n;
            let prev = start + (k + n - 1) % n;
            edges.push([head as i64, face, next as i64, prev as i64, -1]);
        }
        for (k, &head) in verts.iter().enumerate() {
            let tail = verts[(k + n - 1) % n];
            match by_ends.get(&(head, tail)) {
                Some(&t) => {
                    edges[start + k][4] = t as i64;
                    edges[t][4] = (start + k) as i64;
                }
                None => {
                    by_ends.insert((tail, head), start + k);
                }
            }
        }
        i += n;
        face += 1;
    }
    edges.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_match_three() {
        // three.js r165 ParametricGeometries, evaluated in node.
        let close = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12);
        assert!(close(
            klein(0.25, 0.5),
            [2.449293598294706e-16, -2.4492935982947064e-16, -6.0]
        ));
        assert!(close(
            klein(0.75, 0.25),
            [-3.6739403974420594e-16, -2.0, 8.0]
        ));
        assert!(close(
            mobius(0.25, 0.5),
            [-2.0, 2.4492935982947064e-16, -0.25]
        ));
        assert_eq!(plane(2.0, 3.0, 0.5, 0.5), [1.0, 0.0, 1.5]);
    }

    #[test]
    fn merge_offsets_each_index() {
        let tri = MergePart {
            position: vec![0.0; 9],
            normal: None,
            uv: Some(vec![1.0; 6]),
            index: None,
        };
        let quad = MergePart {
            position: vec![1.0; 12],
            normal: Some(vec![0.5; 12]),
            uv: None,
            index: Some(vec![0.0, 1.0, 2.0, 0.0, 2.0, 3.0]),
        };
        let m = merge_geometries(&[tri, quad]);
        assert_eq!(m.position.len(), 21);
        assert_eq!(m.normal[..9], [0.0; 9]);
        assert_eq!(m.normal[9..], [0.5; 12]);
        assert_eq!(m.uv, [vec![1.0; 6], vec![0.0; 8]].concat());
        assert_eq!(m.index, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 3.0, 5.0, 6.0]);
    }

    #[test]
    fn interleave_rows() {
        let r = interleave(
            &[vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0], vec![7.0, 8.0]],
            &[3, 1],
        );
        assert_eq!(r[..3], [0.0, 3.0, 4.0]);
        assert_eq!(r[3..], [1.0, 2.0, 3.0, 7.0, 4.0, 5.0, 6.0, 8.0]);
        assert_eq!(concat(&[vec![1.0], vec![2.0, 3.0]]), vec![1.0, 2.0, 3.0]);
    }

    #[test]
    fn bytes_count_an_interleaved_share() {
        let b = estimate_bytes(
            &[4.0, 4.0],
            &[3.0, 2.0],
            &[4.0, 4.0],
            &[48.0, 80.0],
            &[0, 1],
            12.0,
        );
        assert_eq!(b, 48.0 + 32.0 + 12.0);
    }

    #[test]
    fn strip_pairs() {
        let s = strip_to_segments(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 9.0]);
        assert_eq!(
            s,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0]
        );
        assert!(strip_to_segments(&[1.0, 2.0, 3.0]).is_empty());
    }

    #[test]
    fn tetrahedron_edges_all_have_twins() {
        let loops = [3, 0, 1, 2, 3, 0, 3, 1, 3, 1, 3, 2, 3, 2, 3, 0];
        let he = half_edges(&loops);
        let e = 12;
        assert_eq!(he.len(), e * 5);
        for k in 0..e {
            let twin = he[k * 5 + 4];
            assert!(twin >= 0, "edge {k}");
            assert_eq!(he[twin as usize * 5 + 4], k as i64);
            let next = he[k * 5 + 2] as usize;
            assert_eq!(he[next * 5 + 3], k as i64, "next's prev");
        }
        assert_eq!(
            (he[9 * 5], he[9 * 5 + 1]),
            (2, 3),
            "the last face's first edge"
        );
    }
}
