//! What MuJoCo's compiler builds for signed-distance queries on a mesh:
//! the bounding-volume hierarchy of its triangles (`mjCBoundingVolume-
//! Hierarchy`) and, for meshes an `sdf` geom uses, an octree around it
//! whose corners hold the signed distance to the surface (`mjCOctree`),
//! interpolated trilinearly inside each leaf.

use super::math::*;
use std::collections::{HashMap, VecDeque};

const EPS: f64 = 1e-14; // the compiler's mjEPS

/// A hierarchy of boxes, each `[center, half-size]`, two children or a
/// leaf's element.
#[derive(Debug, Clone, Default)]
pub struct Bvh {
    pub aabb: Vec<[f64; 6]>,
    pub child: Vec<[i32; 2]>,
    pub nodeid: Vec<i32>,
}

/// The mesh's triangles' hierarchy (`mjCMesh::SetBoundingVolume`, then
/// `CreateBVH`): each triangle placed by its circumcentre and bounded by
/// its box, split at the median along the longest side.
pub fn mesh_bvh(vert: &[V3], faces: &[[usize; 3]]) -> Bvh {
    let mut boxes = Vec::with_capacity(faces.len());
    let mut centers = Vec::with_capacity(faces.len());
    for f in faces {
        let mut a = [
            f64::MAX,
            f64::MAX,
            f64::MAX,
            -f64::MAX,
            -f64::MAX,
            -f64::MAX,
        ];
        for &v in f {
            for k in 0..3 {
                a[k] = a[k].min(vert[v][k]);
                a[k + 3] = a[k + 3].max(vert[v][k]);
            }
        }
        boxes.push([
            0.5 * (a[0] + a[3]),
            0.5 * (a[1] + a[4]),
            0.5 * (a[2] + a[5]),
            0.5 * (a[3] - a[0]),
            0.5 * (a[4] - a[1]),
            0.5 * (a[5] - a[2]),
        ]);
        // `MakeCenter`: the circumcentre.
        let (p0, p1, p2) = (vert[f[0]], vert[f[1]], vert[f[2]]);
        let a = sub(p0, p2);
        let b = sub(p1, p2);
        let nrm = cross(a, b);
        let na = a[0] * a[0] + a[1] * a[1] + a[2] * a[2];
        let nb = b[0] * b[0] + b[1] * b[1] + b[2] * b[2];
        let area = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
        let vec = [
            na * b[0] - nb * a[0],
            na * b[1] - nb * a[1],
            na * b[2] - nb * a[2],
        ];
        let res = cross(vec, nrm);
        centers.push([
            res[0] / (2.0 * area * area) + p2[0],
            res[1] / (2.0 * area * area) + p2[1],
            res[2] / (2.0 * area * area) + p2[2],
        ]);
    }
    let mut out = Bvh::default();
    let mut elems: Vec<usize> = (0..faces.len()).collect();
    make_bvh(&mut out, &mut elems, &to_aamm(&boxes), &centers);
    out
}

/// Boxes `[center, half-size]` as MuJoCo reads them into `[min, max]`.
fn to_aamm(boxes: &[[f64; 6]]) -> Vec<[f64; 6]> {
    boxes
        .iter()
        .map(|b| {
            [
                b[0] - b[3],
                b[1] - b[4],
                b[2] - b[5],
                b[0] + b[3],
                b[1] + b[4],
                b[2] + b[5],
            ]
        })
        .collect()
}

/// A body's geoms' hierarchy in its inertial frame (`mjCBody::ComputeBVH`):
/// each colliding geom's box (`aabb`, in its own frame) turned by its pose
/// into that frame, placed at its position there. `geoms` are the body's
/// geoms with their pose in the body and their box; `None` when none
/// collide.
pub fn body_bvh(ipos: V3, iquat: [f64; 4], geoms: &[(usize, V3, [f64; 4], [f64; 6])]) -> Bvh {
    let qinv = [iquat[0], -iquat[1], -iquat[2], -iquat[3]];
    let mut aamms = Vec::new();
    let mut lpos = Vec::new();
    let mut ids = Vec::new();
    for &(id, pos, quat, aabb) in geoms {
        lpos.push(rot_vec_quat(sub(pos, ipos), qinv));
        let a = [
            aabb[0] - aabb[3],
            aabb[1] - aabb[4],
            aabb[2] - aabb[5],
            aabb[0] + aabb[3],
            aabb[1] + aabb[4],
            aabb[2] + aabb[5],
        ];
        let mut mm = [
            f64::MAX,
            f64::MAX,
            f64::MAX,
            -f64::MAX,
            -f64::MAX,
            -f64::MAX,
        ];
        for v in 0..8 {
            let vert = [
                if v & 1 != 0 { a[3] } else { a[0] },
                if v & 2 != 0 { a[4] } else { a[1] },
                if v & 4 != 0 { a[5] } else { a[2] },
            ];
            let mut b = rot_vec_quat(vert, quat);
            b[0] += pos[0] - ipos[0];
            b[1] += pos[1] - ipos[1];
            b[2] += pos[2] - ipos[2];
            let w = rot_vec_quat(b, qinv);
            for k in 0..3 {
                mm[k] = mm[k].min(w[k]);
                mm[k + 3] = mm[k + 3].max(w[k]);
            }
        }
        aamms.push(mm);
        ids.push(id);
    }
    let mut out = Bvh::default();
    let mut elems: Vec<usize> = (0..geoms.len()).collect();
    make_bvh(&mut out, &mut elems, &aamms, &lpos);
    // Leaves name the geoms.
    for n in &mut out.nodeid {
        if *n >= 0 {
            *n = ids[*n as usize] as i32;
        }
    }
    out
}

/// A hierarchy over boxes placed at their centres (`CreateBVH` over a
/// flex's element boxes).
pub fn boxes_bvh(boxes: &[[f64; 6]]) -> Bvh {
    let centers: Vec<V3> = boxes.iter().map(|b| [b[0], b[1], b[2]]).collect();
    let mut out = Bvh::default();
    let mut elems: Vec<usize> = (0..boxes.len()).collect();
    make_bvh(&mut out, &mut elems, &to_aamm(boxes), &centers);
    out
}

fn make_bvh(out: &mut Bvh, elems: &mut [usize], aamms: &[[f64; 6]], lpos: &[V3]) -> i32 {
    let n = elems.len();
    if n == 0 {
        return -1;
    }
    let mut aamm = [
        f64::MAX,
        f64::MAX,
        f64::MAX,
        -f64::MAX,
        -f64::MAX,
        -f64::MAX,
    ];
    for &e in elems.iter() {
        let b = &aamms[e];
        for k in 0..3 {
            aamm[k] = aamm[k].min(b[k]);
            aamm[k + 3] = aamm[k + 3].max(b[k + 3]);
        }
    }
    for i in 0..3 {
        if (aamm[i] - aamm[i + 3]).abs() < EPS {
            aamm[i] -= EPS;
            aamm[i + 3] += EPS;
        }
    }
    let index = out.aabb.len();
    out.child.push([-1, -1]);
    out.nodeid.push(-1);
    out.aabb.push([
        (aamm[3] + aamm[0]) / 2.0,
        (aamm[4] + aamm[1]) / 2.0,
        (aamm[5] + aamm[2]) / 2.0,
        (aamm[3] - aamm[0]) / 2.0,
        (aamm[4] - aamm[1]) / 2.0,
        (aamm[5] - aamm[2]) / 2.0,
    ]);
    if n == 1 {
        out.nodeid[index] = elems[0] as i32;
        return index as i32;
    }
    let edges = [aamm[3] - aamm[0], aamm[4] - aamm[1], aamm[5] - aamm[2]];
    let mut axis = 0;
    if edges[1] >= edges[0] + EPS {
        axis = 1;
    }
    if edges[2] >= edges[axis] + EPS {
        axis = 2;
    }
    // The median by position, ties within `mjEPS` by element. That order
    // is not transitive, so which elements land on which side is
    // libc++'s `nth_element`'s, reproduced step for step.
    let less = |a: usize, b: usize| {
        let (pa, pb) = (lpos[a][axis], lpos[b][axis]);
        if (pa - pb).abs() > EPS {
            pa < pb
        } else {
            a < b
        }
    };
    let m = n / 2;
    nth_element(elems, m, &less);
    let (left, right) = elems.split_at_mut(m);
    if m > 0 {
        out.child[index][0] = make_bvh(out, left, aamms, lpos);
    }
    if m != n {
        out.child[index][1] = make_bvh(out, right, aamms, lpos);
    }
    index as i32
}

/// libc++'s `__sort3` (the branching one): sorts three, says if it swapped.
fn sort3(v: &mut [usize], x: usize, y: usize, z: usize, c: &dyn Fn(usize, usize) -> bool) -> bool {
    if !c(v[y], v[x]) {
        if !c(v[z], v[y]) {
            return false;
        }
        v.swap(y, z);
        if c(v[y], v[x]) {
            v.swap(x, y);
        }
        return true;
    }
    if c(v[z], v[y]) {
        v.swap(x, z);
        return true;
    }
    v.swap(x, y);
    if c(v[z], v[y]) {
        v.swap(y, z);
    }
    true
}

/// libc++'s `__selection_sort`.
fn selection_sort(v: &mut [usize], first: usize, last: usize, c: &dyn Fn(usize, usize) -> bool) {
    let mut f = first;
    while f != last - 1 {
        let mut min = f;
        for i in f + 1..last {
            if c(v[i], v[min]) {
                min = i;
            }
        }
        if min != f {
            v.swap(f, min);
        }
        f += 1;
    }
}

/// libc++'s `std::nth_element` (`__nth_element`), step for step, so that
/// an order that is not quite transitive splits as MuJoCo's compiler does.
fn nth_element(v: &mut [usize], nth: usize, c: &dyn Fn(usize, usize) -> bool) {
    let (mut first, mut last) = (0usize, v.len());
    const LIMIT: usize = 7;
    loop {
        if nth == last {
            return;
        }
        let len = last - first;
        match len {
            0 | 1 => return,
            2 => {
                if c(v[last - 1], v[first]) {
                    v.swap(first, last - 1);
                }
                return;
            }
            3 => {
                sort3(v, first, first + 1, last - 1, c);
                return;
            }
            _ => {}
        }
        if len <= LIMIT {
            selection_sort(v, first, last, c);
            return;
        }
        let mut m = first + len / 2;
        let lm1 = last - 1;
        let mut n_swaps = sort3(v, first, m, lm1, c) as u32;
        let mut i = first;
        let mut j = lm1;
        let mut restart = false;
        if !c(v[i], v[m]) {
            // Guard for the downward search.
            let mut found = false;
            loop {
                j -= 1;
                if i == j {
                    break;
                }
                if c(v[j], v[m]) {
                    found = true;
                    break;
                }
            }
            if found {
                v.swap(i, j);
                n_swaps += 1;
            } else {
                i += 1;
                j = last;
                j -= 1;
                if !c(v[first], v[j]) {
                    loop {
                        if i == j {
                            return;
                        } else if c(v[first], v[i]) {
                            v.swap(i, j);
                            n_swaps += 1;
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                }
                if i == j {
                    return;
                }
                loop {
                    while !c(v[first], v[i]) {
                        i += 1;
                    }
                    loop {
                        j -= 1;
                        if !c(v[first], v[j]) {
                            break;
                        }
                    }
                    if i >= j {
                        break;
                    }
                    v.swap(i, j);
                    n_swaps += 1;
                    i += 1;
                }
                if nth < i {
                    return;
                }
                first = i;
                restart = true;
            }
        }
        if restart {
            continue;
        }
        i += 1;
        if i < j {
            loop {
                while c(v[i], v[m]) {
                    i += 1;
                }
                loop {
                    j -= 1;
                    if c(v[j], v[m]) {
                        break;
                    }
                }
                if i >= j {
                    break;
                }
                v.swap(i, j);
                n_swaps += 1;
                if m == i {
                    m = j;
                }
                i += 1;
            }
        }
        if i != m && c(v[m], v[i]) {
            v.swap(i, m);
            n_swaps += 1;
        }
        if nth == i {
            return;
        }
        if n_swaps == 0 {
            if nth < i {
                let (mut jj, mut mm) = (first, first);
                let sorted = loop {
                    jj += 1;
                    if jj == i {
                        break true;
                    }
                    if c(v[jj], v[mm]) {
                        break false;
                    }
                    mm = jj;
                };
                if sorted {
                    return;
                }
            } else {
                let (mut jj, mut mm) = (i, i);
                let sorted = loop {
                    jj += 1;
                    if jj == last {
                        break true;
                    }
                    if c(v[jj], v[mm]) {
                        break false;
                    }
                    mm = jj;
                };
                if sorted {
                    return;
                }
            }
        }
        if nth < i {
            last = i;
        } else {
            i += 1;
            first = i;
        }
    }
}

fn point_box_dist_sq(p: V3, aabb: &[f64; 6]) -> f64 {
    let mut d = 0.0;
    for i in 0..3 {
        let lo = aabb[i] - aabb[i + 3];
        let hi = aabb[i] + aabb[i + 3];
        if p[i] < lo {
            d += (lo - p[i]) * (lo - p[i]);
        } else if p[i] > hi {
            d += (p[i] - hi) * (p[i] - hi);
        }
    }
    d
}

/// Squared distance from `p` to a triangle, and the nearest point's
/// barycentric coordinates (`pointTriDistSqWithUV`).
fn point_tri(p: V3, v0: V3, v1: V3, v2: V3) -> (f64, f64, f64) {
    let ab = sub(v1, v0);
    let ac = sub(v2, v0);
    let ap = sub(p, v0);
    let d3 = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let d1 = d3(ab, ap);
    let d2 = d3(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (d3(ap, ap), 0.0, 0.0);
    }
    let bp = sub(p, v1);
    let dd3 = d3(ab, bp);
    let d4 = d3(ac, bp);
    if dd3 >= 0.0 && d4 <= dd3 {
        return (d3(bp, bp), 1.0, 0.0);
    }
    let dist = |c: V3| {
        (p[0] - c[0]) * (p[0] - c[0])
            + (p[1] - c[1]) * (p[1] - c[1])
            + (p[2] - c[2]) * (p[2] - c[2])
    };
    let vc = d1 * d4 - dd3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && dd3 <= 0.0 {
        let u = d1 / (d1 - dd3);
        let c = [v0[0] + u * ab[0], v0[1] + u * ab[1], v0[2] + u * ab[2]];
        return (dist(c), u, 0.0);
    }
    let cp = sub(p, v2);
    let d5 = d3(ab, cp);
    let d6 = d3(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (d3(cp, cp), 0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let v = d2 / (d2 - d6);
        let c = [v0[0] + v * ac[0], v0[1] + v * ac[1], v0[2] + v * ac[2]];
        return (dist(c), 0.0, v);
    }
    let va = dd3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - dd3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - dd3) / ((d4 - dd3) + (d5 - d6));
        let bc = sub(v2, v1);
        let c = [v1[0] + w * bc[0], v1[1] + w * bc[1], v1[2] + w * bc[2]];
        return (dist(c), 1.0 - w, w);
    }
    let denom = 1.0 / (va + vb + vc);
    let u = vb * denom;
    let v = vc * denom;
    let c = [
        v0[0] + u * ab[0] + v * ac[0],
        v0[1] + u * ab[1] + v * ac[1],
        v0[2] + u * ab[2] + v * ac[2],
    ];
    (dist(c), u, v)
}

#[allow(clippy::too_many_arguments)]
fn closest(
    bvh: &Bvh,
    vert: &[V3],
    faces: &[[usize; 3]],
    node: usize,
    p: V3,
    best: &mut (f64, i32, f64, f64),
) {
    if point_box_dist_sq(p, &bvh.aabb[node]) >= best.0 {
        return;
    }
    let [l, r] = bvh.child[node];
    if l == -1 && r == -1 {
        let fi = bvh.nodeid[node];
        if fi >= 0 {
            let f = faces[fi as usize];
            let (d, u, v) = point_tri(p, vert[f[0]], vert[f[1]], vert[f[2]]);
            if d < best.0 {
                *best = (d, fi, u, v);
            }
        }
        return;
    }
    if l >= 0 {
        closest(bvh, vert, faces, l as usize, p, best);
    }
    if r >= 0 {
        closest(bvh, vert, faces, r as usize, p, best);
    }
}

/// Signed distance from `p` to the mesh: to its nearest triangle, negative
/// behind it (`querySignedDistance`).
pub fn signed_distance(bvh: &Bvh, vert: &[V3], faces: &[[usize; 3]], p: V3) -> f64 {
    if bvh.aabb.is_empty() {
        return 0.0;
    }
    let mut best = (1e20, -1, 0.0, 0.0);
    closest(bvh, vert, faces, 0, p, &mut best);
    let dist = best.0.sqrt();
    let mut sign = 1.0;
    if best.1 >= 0 {
        let f = faces[best.1 as usize];
        let (v0, v1, v2) = (vert[f[0]], vert[f[1]], vert[f[2]]);
        let e1 = sub(v1, v0);
        let e2 = sub(v2, v0);
        let mut normal = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let (bu, bv) = (best.2, best.3);
        let c = [
            v0[0] + bu * (v1[0] - v0[0]) + bv * (v2[0] - v0[0]),
            v0[1] + bu * (v1[1] - v0[1]) + bv * (v2[1] - v0[1]),
            v0[2] + bu * (v1[2] - v0[2]) + bv * (v2[2] - v0[2]),
        ];
        let u = sub(p, c);
        let dot = u[0] * normal[0] + u[1] * normal[1] + u[2] * normal[2];
        let len = normvec(&mut normal);
        let eps = 1e-12 * len * dist;
        sign = if dot > eps { 1.0 } else { -1.0 };
    }
    sign * dist
}

/// An octree whose leaves interpolate the signed distance.
#[derive(Debug, Clone, Default)]
pub struct Octree {
    pub aabb: Vec<[f64; 6]>,
    pub child: Vec<[i32; 8]>,
    pub coeff: Vec<[f64; 8]>,
}

#[derive(Clone)]
struct Node {
    level: i32,
    parent: i32,
    slot: i32,
    child: [i32; 8],
    vertid: [usize; 8],
    aamm: [f64; 6],
}

type Tri = [V3; 3];

struct Builder {
    node: Vec<Node>,
    vert: Vec<V3>,
    map: HashMap<[u64; 3], usize>,
    hang: Vec<Vec<usize>>,
}

fn key(p: V3) -> [u64; 3] {
    // ±0 are one point, as MuJoCo's hash and tolerance make them.
    p.map(|x| if x == 0.0 { 0 } else { x.to_bits() })
}

impl Builder {
    fn place(&mut self, n: usize, parent: i32, slot: i32, level: i32) {
        self.node[n].level = level;
        self.node[n].parent = parent;
        self.node[n].slot = slot;
        if parent != -1 {
            let p = parent as usize;
            self.node[p].child[slot as usize] = n as i32;
            let pa = self.node[p].aamm;
            let s = slot;
            let a = &mut self.node[n].aamm;
            a[0] = if s & 1 != 0 {
                (pa[3] + pa[0]) / 2.0
            } else {
                pa[0]
            };
            a[1] = if s & 2 != 0 {
                (pa[4] + pa[1]) / 2.0
            } else {
                pa[1]
            };
            a[2] = if s & 4 != 0 {
                (pa[5] + pa[2]) / 2.0
            } else {
                pa[2]
            };
            a[3] = if s & 1 != 0 {
                pa[3]
            } else {
                (pa[0] + pa[3]) / 2.0
            };
            a[4] = if s & 2 != 0 {
                pa[4]
            } else {
                (pa[1] + pa[4]) / 2.0
            };
            a[5] = if s & 4 != 0 {
                pa[5]
            } else {
                (pa[2] + pa[5]) / 2.0
            };
        }
        let a = self.node[n].aamm;
        for i in 0..8 {
            let v = [
                if i & 1 != 0 { a[3] } else { a[0] },
                if i & 2 != 0 { a[4] } else { a[1] },
                if i & 4 != 0 { a[5] } else { a[2] },
            ];
            let id = match self.map.get(&key(v)) {
                Some(&id) => id,
                None => {
                    let id = self.vert.len();
                    self.map.insert(key(v), id);
                    self.vert.push(v);
                    id
                }
            };
            self.node[n].vertid[i] = id;
            self.node[n].child[i] = -1;
        }
    }

    fn subdivide(&mut self, n: usize) -> [usize; 8] {
        let level = self.node[n].level + 1;
        let mut out = [0; 8];
        for (i, o) in out.iter_mut().enumerate() {
            let idx = self.node.len();
            self.node.push(Node {
                level: 0,
                parent: -1,
                slot: -1,
                child: [-1; 8],
                vertid: [0; 8],
                aamm: [0.0; 6],
            });
            self.place(idx, n as i32, i as i32, level);
            *o = idx;
        }
        out
    }

    fn coarse_neighbor(&self, n: i32, dir: usize) -> i32 {
        if n == -1 {
            return -1;
        }
        let parent = self.node[n as usize].parent;
        if parent == -1 {
            return -1;
        }
        let slot = self.node[n as usize].slot;
        let (dim, side) = (dir / 2, dir % 2);
        let bit = 1 << dim;
        if (side != 0) != ((slot & bit) != 0) {
            self.node[parent as usize].child[(slot ^ bit) as usize]
        } else {
            self.coarse_neighbor(parent, dir)
        }
    }

    fn neighbor(&self, n: usize, dir: usize) -> i32 {
        let mut result = self.coarse_neighbor(n as i32, dir);
        if result == -1 {
            return -1;
        }
        let a = self.node[n].aamm;
        let c = [
            (a[0] + a[3]) / 2.0,
            (a[1] + a[4]) / 2.0,
            (a[2] + a[5]) / 2.0,
        ];
        while self.node[result as usize].child[0] != -1 {
            let r = self.node[result as usize].aamm;
            let rc = [
                (r[0] + r[3]) / 2.0,
                (r[1] + r[4]) / 2.0,
                (r[2] + r[5]) / 2.0,
            ];
            let mut slot = 0;
            for k in 0..3 {
                if c[k] > rc[k] {
                    slot |= 1 << k;
                }
            }
            let (dim, side) = (dir / 2, dir % 2);
            let bit = 1 << dim;
            let op = (side != 1) as i32;
            slot = (slot & !bit) | (op * bit);
            result = self.node[result as usize].child[slot as usize];
        }
        result
    }

    fn balance(&mut self) {
        loop {
            let leaves: Vec<usize> = (0..self.node.len())
                .filter(|&i| self.node[i].child[0] == -1)
                .collect();
            let mut todo = Vec::new();
            for &leaf in &leaves {
                for dir in 0..6 {
                    let nb = self.neighbor(leaf, dir);
                    if nb == -1 {
                        continue;
                    }
                    let (ln, ll) = (self.node[nb as usize].level, self.node[leaf].level);
                    if ln > ll + 1 {
                        todo.push(leaf);
                    }
                    if ll > ln + 1 {
                        todo.push(nb as usize);
                    }
                }
            }
            if todo.is_empty() {
                break;
            }
            for n in todo {
                if self.node[n].child[0] == -1 {
                    self.subdivide(n);
                }
            }
        }
    }

    fn mark_hanging(&mut self) {
        self.hang = vec![Vec::new(); self.vert.len()];
        let leaves: Vec<usize> = (0..self.node.len())
            .filter(|&i| self.node[i].child[0] == -1)
            .collect();
        for &leaf in &leaves {
            for dir in 0..6 {
                let nb = self.neighbor(leaf, dir);
                if nb == -1 || self.node[nb as usize].level >= self.node[leaf].level {
                    continue;
                }
                let nb = nb as usize;
                let (dim, side) = (dir / 2, dir % 2);
                for i in 0..4 {
                    let d1 = (dim + 1) % 3;
                    let d2 = (dim + 2) % 3;
                    let v_idx = (side << dim) | ((i & 1) << d1) | (((i >> 1) & 1) << d2);
                    let hv = self.node[leaf].vertid[v_idx];
                    if !self.hang[hv].is_empty() {
                        continue;
                    }
                    let p = self.vert[hv];
                    let na = self.node[nb].aamm;
                    let mut is_min = [false; 3];
                    let mut is_max = [false; 3];
                    let mut planes = 0;
                    for d in 0..3 {
                        is_min[d] = (p[d] - na[d]).abs() < 1e-9;
                        is_max[d] = (p[d] - na[d + 3]).abs() < 1e-9;
                        if is_min[d] || is_max[d] {
                            planes += 1;
                        }
                    }
                    let idx = |b: [usize; 3]| (b[2] << 2) | (b[1] << 1) | b[0];
                    if planes == 2 {
                        let mid = (0..3).find(|&d| !is_min[d] && !is_max[d]).unwrap();
                        let mut bits = [0usize; 3];
                        bits[(mid + 1) % 3] = is_max[(mid + 1) % 3] as usize;
                        bits[(mid + 2) % 3] = is_max[(mid + 2) % 3] as usize;
                        let a = self.node[nb].vertid[idx(bits)];
                        bits[mid] = 1;
                        let b = self.node[nb].vertid[idx(bits)];
                        self.hang[hv].push(a);
                        self.hang[hv].push(b);
                    } else if planes == 1 {
                        let face = (0..3).find(|&d| is_min[d] || is_max[d]).unwrap();
                        let mut bits = [0usize; 3];
                        bits[face] = is_max[face] as usize;
                        for j in 0..4 {
                            bits[(face + 1) % 3] = j & 1;
                            bits[(face + 2) % 3] = (j >> 1) & 1;
                            let v = self.node[nb].vertid[idx(bits)];
                            self.hang[hv].push(v);
                        }
                    }
                }
            }
        }
    }
}

/// The compiler's `boxTriangle` (Schwarz and Seidel's overlap test).
fn box_triangle(v: &Tri, aamm: &[f64; 6]) -> bool {
    for i in 0..3 {
        if v[0][i] < aamm[i] && v[1][i] < aamm[i] && v[2][i] < aamm[i] {
            return false;
        }
        let j = i + 3;
        if v[0][i] > aamm[j] && v[1][i] > aamm[j] && v[2][i] > aamm[j] {
            return false;
        }
    }
    let mut e = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            e[i][j] = v[(i + 1) % 3][j] - v[i][j];
        }
    }
    let n = [
        e[0][1] * e[1][2] - e[0][2] * e[1][1],
        e[0][2] * e[1][0] - e[0][0] * e[1][2],
        e[0][0] * e[1][1] - e[0][1] * e[1][0],
    ];
    let size = [aamm[3] - aamm[0], aamm[4] - aamm[1], aamm[5] - aamm[2]];
    let c = [
        if n[0] > 0.0 { size[0] } else { 0.0 },
        if n[1] > 0.0 { size[1] } else { 0.0 },
        if n[2] > 0.0 { size[2] } else { 0.0 },
    ];
    let c1 = [c[0] - v[0][0], c[1] - v[0][1], c[2] - v[0][2]];
    let c2 = [
        size[0] - c[0] - v[0][0],
        size[1] - c[1] - v[0][1],
        size[2] - c[2] - v[0][2],
    ];
    let d3 = |a: &[f64], b: &[f64]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    if (d3(&n, aamm) + d3(&n, &c1)) * (d3(&n, aamm) + d3(&n, &c2)) > 0.0 {
        return false;
    }
    for a in 0..3 {
        let b = (a + 1) % 3;
        let c = (a + 2) % 3;
        for i in 0..3 {
            let sign = if n[a] >= 0.0 { 1.0 } else { -1.0 };
            let ne = [-e[i][c] * sign, e[i][b] * sign];
            let vi = [v[i][b], v[i][c]];
            let d = -(ne[0] * vi[0] + ne[1] * vi[1])
                + (size[b] * ne[0]).max(0.0)
                + (size[c] * ne[1]).max(0.0);
            let p = [aamm[b], aamm[c]];
            if ne[0] * p[0] + ne[1] * p[1] + d < 0.0 {
                return false;
            }
        }
    }
    true
}

/// The octree around a mesh (`mjCOctree::CreateOctree`), refined to
/// `max_depth` where triangles pass and balanced, its corners holding the
/// signed distance (`ComputeSdfCoeffs`).
pub fn octree(
    vert: &[V3],
    faces: &[[usize; 3]],
    aamm: &[f64; 6],
    bvh: &Bvh,
    max_depth: i32,
) -> Octree {
    let c = [
        (aamm[0] + aamm[3]) / 2.0,
        (aamm[1] + aamm[4]) / 2.0,
        (aamm[2] + aamm[5]) / 2.0,
    ];
    let h = [
        (aamm[3] - aamm[0]) / 2.0,
        (aamm[4] - aamm[1]) / 2.0,
        (aamm[5] - aamm[2]) / 2.0,
    ];
    let root = [
        c[0] - 1.1 * h[0],
        c[1] - 1.1 * h[1],
        c[2] - 1.1 * h[2],
        c[0] + 1.1 * h[0],
        c[1] + 1.1 * h[1],
        c[2] + 1.1 * h[2],
    ];
    let tris: Vec<Tri> = faces
        .iter()
        .map(|f| [vert[f[0]], vert[f[1]], vert[f[2]]])
        .collect();
    let mut b = Builder {
        node: vec![Node {
            level: 0,
            parent: -1,
            slot: -1,
            child: [-1; 8],
            vertid: [0; 8],
            aamm: root,
        }],
        vert: Vec::new(),
        map: HashMap::new(),
        hang: Vec::new(),
    };
    b.place(0, -1, -1, 0);
    let mut queue: VecDeque<(usize, Vec<usize>)> = VecDeque::new();
    queue.push_back((0, (0..tris.len()).collect()));
    while let Some((n, elems)) = queue.pop_front() {
        let aamm = b.node[n].aamm;
        let colliding: Vec<usize> = elems
            .into_iter()
            .filter(|&t| box_triangle(&tris[t], &aamm))
            .collect();
        if colliding.is_empty() || b.node[n].level >= max_depth {
            continue;
        }
        for k in b.subdivide(n) {
            queue.push_back((k, colliding.clone()));
        }
    }
    b.balance();
    b.mark_hanging();

    // Distances, breadth first so hanging corners find their parents'.
    let nv = b.vert.len();
    let mut coeffs = vec![0.0; nv];
    let mut done = vec![false; nv];
    let mut queue = VecDeque::from([0usize]);
    while let Some(n) = queue.pop_front() {
        for j in 0..8 {
            let v = b.node[n].vertid[j];
            if done[v] {
                continue;
            }
            coeffs[v] = if b.hang[v].is_empty() {
                signed_distance(bvh, vert, faces, b.vert[v])
            } else {
                b.hang[v].iter().map(|&d| coeffs[d]).sum::<f64>() / b.hang[v].len() as f64
            };
            done[v] = true;
        }
        for &k in &b.node[n].child {
            if k != -1 {
                queue.push_back(k as usize);
            }
        }
    }
    Octree {
        aabb: b
            .node
            .iter()
            .map(|n| {
                let a = n.aamm;
                [
                    (a[0] + a[3]) / 2.0,
                    (a[1] + a[4]) / 2.0,
                    (a[2] + a[5]) / 2.0,
                    (a[3] - a[0]) / 2.0,
                    (a[4] - a[1]) / 2.0,
                    (a[5] - a[2]) / 2.0,
                ]
            })
            .collect(),
        child: b.node.iter().map(|n| n.child).collect(),
        coeff: b.node.iter().map(|n| n.vertid.map(|v| coeffs[v])).collect(),
    }
}

#[cfg(test)]
mod tests {
    /// Writes a scene's first sdf mesh's octree and hierarchy as MuJoCo's
    /// probe does, for comparing against it.
    use super::Octree;
    #[test]
    #[ignore]
    fn dump_octree() {
        use std::fmt::Write;
        let path = std::env::var("SDF_SCENE").unwrap();
        let xml = std::fs::read_to_string(&path).unwrap();
        let robot =
            threers::loaders::robot::parse_mjcf(&xml, &threers::loaders::robot::NoAssets).unwrap();
        let m = super::super::model::Model::compile(&robot).unwrap();
        let gi: usize = std::env::var("SDF_GEOM")
            .map(|v| v.parse().unwrap())
            .unwrap_or(1);
        let mesh = m.geoms[gi].mesh.as_ref().unwrap();
        let empty = Octree::default();
        let o = mesh.octree.as_ref().unwrap_or(&empty);
        let mut s = String::new();
        for i in 0..o.aabb.len() {
            write!(s, "N {i}").unwrap();
            for x in o.aabb[i] {
                write!(s, " {x:?}").unwrap();
            }
            for x in o.child[i] {
                write!(s, " {x}").unwrap();
            }
            for x in o.coeff[i] {
                write!(s, " {x:?}").unwrap();
            }
            s.push('\n');
        }
        for i in 0..mesh.bvh.aabb.len() {
            write!(s, "B {i}").unwrap();
            for x in mesh.bvh.aabb[i] {
                write!(s, " {x:?}").unwrap();
            }
            writeln!(
                s,
                " {} {} {}",
                mesh.bvh.child[i][0], mesh.bvh.child[i][1], mesh.bvh.nodeid[i]
            )
            .unwrap();
        }
        std::fs::write("/tmp/rs_oct.txt", s).unwrap();
    }
}
