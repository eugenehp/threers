//! MuJoCo's analytic flex colliders (`engine_collision_flex.c`): a box
//! or a capsule against a cloth triangle or a tetrahedron of some radius, written as MuJoCo
//! writes them, operation for operation.

use super::collision::{clip_half_plane, tri_weights, Pre};
use super::flex::Flex;
use super::math::*;
use super::model::*;
use super::Data;

/// `mjMAXCONPAIR`.
const MAXCONPAIR: usize = 50;
/// `mjBOXBOX_MAXVERT`.
const MAXVERT: usize = 12;
/// `mjMAXVAL`.
const MAXVAL: f64 = 1e10;

fn pre(dist: f64, pos: V3, normal: V3) -> Pre {
    Pre {
        dist,
        pos,
        normal,
        tangent: [0.0; 3],
    }
}

/// `mju_clip`.
fn clip(x: f64, min: f64, max: f64) -> f64 {
    if x < min {
        min
    } else if x > max {
        max
    } else {
        x
    }
}

/// `mjMAX` and `mjMIN`.
fn mx(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}
fn mn(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `clampSeg`: t clamped to [0, 1] and s on the first segment
/// recomputed there.
fn clamp_seg(s: f64, t: f64, s_lo: f64, s_hi: f64) -> [f64; 2] {
    if t < 0.0 {
        [clip(s_lo, 0.0, 1.0), 0.0]
    } else if t > 1.0 {
        [clip(s_hi, 0.0, 1.0), 1.0]
    } else {
        [s, t]
    }
}

/// `mjc_segWeights`: the weights in [0, 1] of the closest points of
/// segments `ab` and `cd`; the number of pairs (two when parallel) and
/// `{s1, t1, s2, t2}`.
pub(super) fn seg_weights(a: V3, b: V3, c: V3, d: V3) -> (usize, [f64; 4]) {
    const SIN2: f64 = 1e-8;
    let d1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let d2 = [d[0] - c[0], d[1] - c[1], d[2] - c[2]];
    let ca = [a[0] - c[0], a[1] - c[1], a[2] - c[2]];
    let dot1 = dot(d1, d1);
    let dot2 = dot(d2, d2);
    let dot3 = dot(d2, ca);
    let dot4 = dot(d1, ca);
    let dot5 = dot(d1, d2);
    let mut w = [0.0; 4];
    if dot1 <= MINVAL && dot2 <= MINVAL {
        return (1, w);
    }
    if dot1 <= MINVAL {
        w[1] = clip(dot3 / dot2, 0.0, 1.0);
        return (1, w);
    }
    if dot2 <= MINVAL {
        w[0] = clip(-dot4 / dot1, 0.0, 1.0);
        return (1, w);
    }
    let s_lo = -dot4 / dot1;
    let s_hi = (dot5 - dot4) / dot1;
    let cr = cross(d1, d2);
    let det = dot(cr, cr);
    if det > SIN2 * dot1 * dot2 {
        let cross_ca = cross(d2, ca);
        let s = clip(dot(cr, cross_ca) / det, 0.0, 1.0);
        let r = clamp_seg(s, (dot5 * s + dot3) / dot2, s_lo, s_hi);
        return (1, [r[0], r[1], 0.0, 0.0]);
    }
    let r0 = clamp_seg(0.0, dot3 / dot2, s_lo, s_hi);
    let r1 = clamp_seg(1.0, (dot5 + dot3) / dot2, s_lo, s_hi);
    (2, [r0[0], r0[1], r1[0], r1[1]])
}

/// `clipPlaneSlack`: a convex polygon cut to `dot(nrm, x - pnt) <= slack`.
fn clip_plane_slack(poly: &[V3], nrm: V3, pnt: V3, slack: f64) -> Vec<V3> {
    let nin = poly.len();
    let d: Vec<f64> = poly
        .iter()
        .map(|p| dot(nrm, sub(*p, pnt)) - slack)
        .collect();
    let mut out: Vec<V3> = Vec::new();
    for k in 0..nin {
        let k1 = if k + 1 == nin { 0 } else { k + 1 };
        if d[k] <= 0.0 && out.len() < MAXVERT {
            out.push(poly[k]);
        }
        if ((d[k] < 0.0 && d[k1] > 0.0) || (d[k] > 0.0 && d[k1] < 0.0)) && out.len() < MAXVERT {
            let dif = sub(poly[k1], poly[k]);
            out.push(add_scl(poly[k], dif, d[k] / (d[k] - d[k1])));
        }
    }
    out
}

/// `triNeighbors`: for each edge k of triangle `e` (opposite its vertex
/// k) the opposite vertex of the triangle across it, none on a boundary;
/// and the masks of the interior edges whose neighbour is active (has no
/// vertex body among the two to skip) and of those this triangle owns
/// (it is the first of the edge's two).
pub(super) fn tri_neighbors(
    f: &Flex,
    e: usize,
    skip_body1: i64,
    skip_body2: i64,
) -> ([Option<usize>; 3], u32, u32) {
    let mut nbr = [None; 3];
    let (mut own, mut active) = (0u32, 0u32);
    if f.dim == 2 && !f.elemedge.is_empty() && !f.flaps.is_empty() {
        let edata = &f.elem[3 * e..3 * e + 3];
        for k in 0..3 {
            let flap = f.flaps[f.elemedge[3 * e + k]];
            if flap[0] >= 0 && flap[1] >= 0 {
                let is_first = flap[0] == edata[k] as i64;
                let vnbr = (if is_first { flap[1] } else { flap[0] }) as usize;
                nbr[k] = Some(vnbr);
                // An interpolated flex's vertices have no body.
                let bv = if f.order > 0 {
                    -1
                } else {
                    f.vertbody[vnbr] as i64
                };
                if bv < 0 || (bv != skip_body1 && bv != skip_body2) {
                    active |= 1 << k;
                    if is_first {
                        own |= 1 << k;
                    }
                }
            }
        }
    }
    (nbr, own, active)
}

/// `boxTriangle`: a box against a triangle of radius `rt`; `nbr[k]` is
/// the opposite vertex of the triangle across edge k ((t2, t3), (t3, t1),
/// (t1, t2)), none on a boundary.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn box_triangle(
    margin: f64,
    pos: V3,
    mat: &M3,
    size: V3,
    t1: V3,
    t2: V3,
    t3: V3,
    rt: f64,
    nbr: [Option<V3>; 3],
) -> Vec<Pre> {
    let touch_rel = 1e-12;
    let pareps = 1e-16;
    let sgneps = 1e-9;
    let dupeps = 1e-14;
    let edgebias = 1e-6;
    let rbound = rt + margin;

    // The triangle in the box's frame.
    let tri = [t1, t2, t3];
    let mut v = [[0.0; 3]; 3];
    let mut scale = mx(size[0], mx(size[1], size[2]));
    for i in 0..3 {
        v[i] = mat_t_vec(mat, sub(tri[i], pos));
        for j in 0..3 {
            let av = v[i][j].abs();
            if av > scale {
                scale = av;
            }
        }
    }
    let touch = touch_rel * scale;

    // Separating axes: the true separation over all 13, and the winning
    // exit axis (0 a box face, 1 the triangle's normal, 2 box edge x
    // triangle edge).
    let mut maxgap = -MAXVAL;
    let mut best_gap = -MAXVAL;
    let mut best_axis = [-1.0, 0.0, 0.0];
    let mut best_kind = 0;
    let mut best_j = 0;
    let mut best_s = -1.0;
    let mut best_imin = 0;
    let mut best_a = 0;
    let mut best_k = 0;

    for j in 0..3 {
        for si in 0..2 {
            let s = if si == 0 { -1.0 } else { 1.0 };
            let mut imin = 0;
            let mut gmin = s * v[0][j];
            for i in 1..3 {
                let val = s * v[i][j];
                if val < gmin {
                    gmin = val;
                    imin = i;
                }
            }
            let gap = gmin - size[j];
            if gap > rbound {
                return Vec::new();
            }
            if gap > maxgap {
                maxgap = gap;
            }
            if gap > best_gap {
                best_gap = gap;
                best_axis = [0.0; 3];
                best_axis[j] = s;
                best_kind = 0;
                best_j = j;
                best_s = s;
                best_imin = imin;
            }
        }
    }

    // The triangle's normal.
    let e1 = sub(v[1], v[0]);
    let e2 = sub(v[2], v[0]);
    let tn = cross(e1, e2);
    let tn2 = dot(tn, tn);
    let valid_tri = tn2 > pareps * dot(e1, e1) * dot(e2, e2);
    let mut plane_straddles = false;
    if valid_tri {
        let nh = scl(tn, 1.0 / tn2.sqrt());
        let rho = size[0] * nh[0].abs() + size[1] * nh[1].abs() + size[2] * nh[2].abs();
        let p0 = dot(nh, v[0]);
        let p1 = dot(nh, v[1]);
        let p2 = dot(nh, v[2]);
        let pmin = mn(p0, mn(p1, p2));
        let pmax = mx(p0, mx(p1, p2));
        plane_straddles = pmin <= rho && pmax >= -rho;
        for si in 0..2 {
            let s = if si == 0 { -1.0 } else { 1.0 };
            let gap = if si == 0 { -pmax - rho } else { pmin - rho };
            if gap > rbound {
                return Vec::new();
            }
            if gap > maxgap {
                maxgap = gap;
            }
            if gap > best_gap {
                best_gap = gap;
                best_axis = scl(nh, s);
                best_kind = 1;
            }
        }
    }
    let best_face_gap = best_gap;
    let best_face_axis = best_axis;
    let best_face_kind = best_kind;

    // The nine edge axes.
    for a in 0..3 {
        let b = (a + 1) % 3;
        let c = (a + 2) % 3;
        for k in 0..3 {
            let te0 = v[(k + 1) % 3];
            let te1 = v[(k + 2) % 3];
            let opp = v[k];
            let f = sub(te1, te0);
            let mut ax = [0.0; 3];
            ax[b] = -f[c];
            ax[c] = f[b];
            let ax2 = ax[b] * ax[b] + ax[c] * ax[c];
            if ax2 <= pareps * dot(f, f) {
                continue;
            }
            let inv = 1.0 / ax2.sqrt();
            ax[b] *= inv;
            ax[c] *= inv;
            let rho = size[b] * ax[b].abs() + size[c] * ax[c].abs();
            let pe0 = dot(ax, te0);
            let pe1 = dot(ax, te1);
            let peo = dot(ax, opp);
            let pmin = mn(peo, mn(pe0, pe1));
            let pmax = mx(peo, mx(pe0, pe1));
            for si in 0..2 {
                let s = if si == 0 { -1.0 } else { 1.0 };
                let gap = if si == 0 { -pmax - rho } else { pmin - rho };
                if gap > rbound {
                    return Vec::new();
                }
                if gap > maxgap {
                    maxgap = gap;
                }
                // Only an edge that is itself supporting can win; an
                // interior edge only by separating the cores.
                if (nbr[k].is_none() || gap > 0.0) && s * (peo - pe0) >= -touch {
                    let thresh = if best_kind != 2 && best_face_gap < 0.0 {
                        best_gap + edgebias * (-best_face_gap)
                    } else {
                        best_gap
                    };
                    if gap > thresh {
                        best_gap = gap;
                        best_axis = scl(ax, s);
                        best_kind = 2;
                        best_a = a;
                        best_k = k;
                    }
                }
            }
        }
    }

    // The best face axis instead of a winning edge axis nearly parallel to
    // it, unless the edge is better by 5% of the face depth.
    if best_kind == 2
        && dot(best_axis, best_face_axis) > 0.99
        && best_gap < best_face_gap + 0.05 * best_face_gap.abs() + MINVAL
    {
        best_kind = best_face_kind;
        best_gap = best_face_gap;
        best_axis = best_face_axis;
    }

    let mut con: Vec<Pre> = Vec::new();

    // Regime 1: the core box and the core triangle are apart.
    if maxgap > touch {
        // (a) The triangle's vertices against the box.
        for i in 0..3 {
            if con.len() >= MAXCONPAIR {
                break;
            }
            let mut p = [0.0; 3];
            for j in 0..3 {
                p[j] = mx(-size[j], mn(size[j], v[i][j]));
            }
            let mut vec = sub(v[i], p);
            let dst = normalize(&mut vec);
            if dst <= MINVAL || dst > rbound {
                continue;
            }
            let dist = dst - rt;
            let normal = mat_vec(mat, vec);
            con.push(pre(
                dist,
                add_scl(tri[i], normal, -(rt + dist / 2.0)),
                normal,
            ));
        }
        // (b) The box's corners against the triangle.
        for i in 0..8 {
            if con.len() >= MAXCONPAIR {
                break;
            }
            let corner = [
                if i & 1 != 0 { size[0] } else { -size[0] },
                if i & 2 != 0 { size[1] } else { -size[1] },
                if i & 4 != 0 { size[2] } else { -size[2] },
            ];
            let w = tri_weights(corner, v[0], v[1], v[2]);
            let mut q = [0.0; 3];
            for j in 0..3 {
                q[j] = w[0] * v[0][j] + w[1] * v[1][j] + w[2] * v[2][j];
            }
            let mut dif = sub(q, corner);
            let dst = normalize(&mut dif);
            if dst > rbound {
                continue;
            }
            let dist = dst - rt;
            let normal = mat_vec(mat, dif);
            let cloc = add_scl(corner, dif, dist / 2.0);
            con.push(pre(dist, add(mat_vec(mat, cloc), pos), normal));
        }
        // (c) The supporting box edges against the triangle's edges.
        for a in 0..3 {
            let b = (a + 1) % 3;
            let c = (a + 2) % 3;
            for k in 0..3 {
                let te0 = v[(k + 1) % 3];
                let te1 = v[(k + 2) % 3];
                let f = sub(te1, te0);
                let mut ax = [0.0; 3];
                ax[b] = -f[c];
                ax[c] = f[b];
                let ax2 = ax[b] * ax[b] + ax[c] * ax[c];
                if ax2 <= pareps * dot(f, f) {
                    continue;
                }
                let inv = 1.0 / ax2.sqrt();
                ax[b] *= inv;
                ax[c] *= inv;
                let pe = dot(ax, te0);
                if pe < 0.0 {
                    ax[b] = -ax[b];
                    ax[c] = -ax[c];
                }
                // The supporting edge's signs, both when a component is
                // near zero.
                let sbs: Vec<f64> = if ax[b].abs() <= sgneps {
                    vec![-1.0, 1.0]
                } else {
                    vec![if ax[b] > 0.0 { 1.0 } else { -1.0 }]
                };
                let scs: Vec<f64> = if ax[c].abs() <= sgneps {
                    vec![-1.0, 1.0]
                } else {
                    vec![if ax[c] > 0.0 { 1.0 } else { -1.0 }]
                };
                for &sb in &sbs {
                    for &sc in &scs {
                        if con.len() >= MAXCONPAIR {
                            break;
                        }
                        let (mut be0, mut be1) = ([0.0; 3], [0.0; 3]);
                        be0[a] = -size[a];
                        be1[a] = size[a];
                        be0[b] = sb * size[b];
                        be1[b] = sb * size[b];
                        be0[c] = sc * size[c];
                        be1[c] = sc * size[c];
                        let (nseg, w) = seg_weights(be0, be1, te0, te1);
                        if nseg != 1
                            || w[0] <= MINVAL
                            || w[0] >= 1.0 - MINVAL
                            || w[1] <= MINVAL
                            || w[1] >= 1.0 - MINVAL
                        {
                            continue;
                        }
                        let (mut p, mut q) = ([0.0; 3], [0.0; 3]);
                        for j in 0..3 {
                            p[j] = be0[j] + w[0] * (be1[j] - be0[j]);
                            q[j] = te0[j] + w[1] * (te1[j] - te0[j]);
                        }
                        let mut vec = sub(q, p);
                        // Outward from the box edge.
                        if vec[b] * sb < -touch || vec[c] * sc < -touch {
                            continue;
                        }
                        let dst = normalize(&mut vec);
                        if dst <= MINVAL || dst > rbound {
                            continue;
                        }
                        // Not an interior edge pushed from the neighbour's
                        // side when the box straddles the plane.
                        if let Some(nb) = nbr[k] {
                            if valid_tri && plane_straddles {
                                let nloc = mat_t_vec(mat, sub(nb, pos));
                                let onbr = sub(nloc, q);
                                if dot(vec, onbr) < 0.0 {
                                    continue;
                                }
                            }
                        }
                        let dist = dst - rt;
                        let normal = mat_vec(mat, vec);
                        let cloc = add_scl(q, vec, -(rt + dist / 2.0));
                        con.push(pre(dist, add(mat_vec(mat, cloc), pos), normal));
                    }
                }
            }
        }
        return con;
    }

    // Regime 2: the cores intersect or touch. The box face depths refined:
    // only the part of the triangle inside a face's lateral prism has to
    // clear that face.
    let sat_gap = best_gap;
    let sat_kind = best_kind;
    let sat_axis = best_axis;
    let mut lat: [Vec<V3>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for j in 0..3 {
        let ax0 = (j + 1) % 3;
        let ay0 = (j + 2) % 3;
        let mut poly: Vec<V3> = v.to_vec();
        poly = clip_half_plane(&poly, ax0, 1.0, size[ax0]);
        poly = clip_half_plane(&poly, ax0, -1.0, size[ax0]);
        poly = clip_half_plane(&poly, ay0, 1.0, size[ay0]);
        poly = clip_half_plane(&poly, ay0, -1.0, size[ay0]);
        lat[j] = poly;
        if lat[j].is_empty() {
            continue;
        }
        for si in 0..2 {
            let s = if si == 0 { -1.0 } else { 1.0 };
            let mut gmin = s * lat[j][0][j];
            for p in &lat[j][1..] {
                let val = s * p[j];
                if val < gmin {
                    gmin = val;
                }
            }
            let gap = gmin - size[j];
            // Grazing cores: a prism part clear of its face is no exit.
            if gap > touch {
                continue;
            }
            let prefer = sat_kind == 2
                && s * sat_axis[j] > 0.99
                && sat_gap < gap + 0.05 * gap.abs() + MINVAL;
            if gap > mx(best_gap, sat_gap) || (prefer && best_gap <= sat_gap) {
                best_gap = gap;
                best_axis = [0.0; 3];
                best_axis[j] = s;
                best_kind = 0;
                best_j = j;
                best_s = s;
            }
        }
    }

    let nrm = mat_vec(mat, best_axis);

    if best_kind == 0 {
        // A box face: the vertices of the triangle clipped to its prism.
        let ax0 = (best_j + 1) % 3;
        let ay0 = (best_j + 2) % 3;
        let cur = &lat[best_j];
        let mut accepted: Vec<[f64; 2]> = Vec::new();
        let dupe2 = dupeps * (size[ax0] * size[ax0] + size[ay0] * size[ay0]) + touch * touch;
        for p in cur {
            if con.len() >= MAXCONPAIR {
                break;
            }
            let dist = best_s * p[best_j] - size[best_j] - rt;
            if dist > margin {
                continue;
            }
            // Vertices above each other along the face axis are one
            // contact: the deepest.
            let cnt = con.len();
            let mut idx = cnt;
            for (q, acc) in accepted.iter().enumerate() {
                let dx = p[ax0] - acc[0];
                let dy = p[ay0] - acc[1];
                if dx * dx + dy * dy <= dupe2 {
                    idx = q;
                    break;
                }
            }
            let mut cpos = add(mat_vec(mat, *p), pos);
            cpos = add_scl(cpos, nrm, -(rt + dist / 2.0));
            if idx < cnt {
                if dist >= con[idx].dist {
                    continue;
                }
                con[idx] = pre(dist, cpos, nrm);
            } else {
                accepted.push([p[ax0], p[ay0]]);
                con.push(pre(dist, cpos, nrm));
            }
        }
        // The triangle misses the face prism: the closest vertex.
        if con.is_empty() && best_gap - rt <= margin {
            let dist = best_gap - rt;
            con.push(pre(
                dist,
                add_scl(tri[best_imin], nrm, -(rt + dist / 2.0)),
                nrm,
            ));
        }
    } else if best_kind == 1 {
        // The triangle's normal: the box corners that project inside it.
        let plane_d = mn(
            dot(best_axis, v[0]),
            mn(dot(best_axis, v[1]), dot(best_axis, v[2])),
        );
        let mut hmin = MAXVAL;
        for i in 0..8 {
            if con.len() >= MAXCONPAIR {
                break;
            }
            let corner = [
                if i & 1 != 0 { size[0] } else { -size[0] },
                if i & 2 != 0 { size[1] } else { -size[1] },
                if i & 4 != 0 { size[2] } else { -size[2] },
            ];
            let h = plane_d - dot(best_axis, corner);
            let dist = h - rt;
            if dist > margin {
                continue;
            }
            let q_proj = add_scl(corner, best_axis, h);
            let w = tri_weights(q_proj, v[0], v[1], v[2]);
            let mut q = [0.0; 3];
            for j in 0..3 {
                q[j] = w[0] * v[0][j] + w[1] * v[1][j] + w[2] * v[2][j];
            }
            let dif = sub(q_proj, q);
            if dot(dif, dif) <= touch * touch {
                hmin = mn(hmin, h);
                let cloc = add_scl(corner, best_axis, dist / 2.0);
                con.push(pre(dist, add(mat_vec(mat, cloc), pos), nrm));
            }
        }
        // The deepest corner is not under the triangle: a box edge or face
        // crosses it deeper; the deepest box point under the triangle.
        if con.len() < MAXCONPAIR && (con.is_empty() || hmin > best_gap + touch) {
            // The outward side planes of the prism the triangle sweeps.
            let mut side = [[0.0; 3]; 3];
            for k in 0..3 {
                let edge = sub(v[(k + 2) % 3], v[(k + 1) % 3]);
                let opp = sub(v[k], v[(k + 1) % 3]);
                side[k] = cross(edge, best_axis);
                if dot(side[k], opp) > 0.0 {
                    side[k] = cross(best_axis, edge);
                }
            }
            let mut fj = if best_axis[1].abs() > best_axis[0].abs() + sgneps {
                1
            } else {
                0
            };
            if best_axis[2].abs() > best_axis[fj].abs() + sgneps {
                fj = 2;
            }
            let mut hdeep = MAXVAL;
            let mut xdeep = [0.0; 3];
            let mut ndeep = 0;
            for jj in 0..3 {
                let j = (fj + jj) % 3;
                if best_axis[j].abs() <= sgneps {
                    continue;
                }
                let ja = (j + 1) % 3;
                let jb = (j + 2) % 3;
                let mut cur: Vec<V3> = vec![[0.0; 3]; 4];
                for (i, p) in cur.iter_mut().enumerate() {
                    p[j] = if best_axis[j] > 0.0 {
                        size[j]
                    } else {
                        -size[j]
                    };
                    p[ja] = if i == 1 || i == 2 {
                        size[ja]
                    } else {
                        -size[ja]
                    };
                    p[jb] = if i >= 2 { size[jb] } else { -size[jb] };
                }
                for k in 0..3 {
                    cur = clip_plane_slack(&cur, side[k], v[(k + 1) % 3], 0.0);
                }
                let mut hface = MAXVAL;
                for p in &cur {
                    hface = mn(hface, plane_d - dot(best_axis, *p));
                }
                if hface >= hdeep - touch {
                    continue;
                }
                hdeep = hface;
                ndeep = 0;
                xdeep = [0.0; 3];
                for p in &cur {
                    if plane_d - dot(best_axis, *p) <= hdeep + touch {
                        xdeep = add(xdeep, *p);
                        ndeep += 1;
                    }
                }
            }
            if ndeep > 0 && hdeep < hmin - touch && hdeep - rt <= margin {
                let s = 1.0 / ndeep as f64;
                let dist = hdeep - rt;
                let mut cloc = scl(xdeep, s);
                cloc = add_scl(cloc, best_axis, dist / 2.0);
                con.push(pre(dist, add(mat_vec(mat, cloc), pos), nrm));
            } else if con.is_empty() && best_gap - rt <= margin {
                // No box face under the triangle: the triangle's point
                // closest to the deepest box corner.
                let deep = [
                    if best_axis[0] >= 0.0 {
                        size[0]
                    } else {
                        -size[0]
                    },
                    if best_axis[1] >= 0.0 {
                        size[1]
                    } else {
                        -size[1]
                    },
                    if best_axis[2] >= 0.0 {
                        size[2]
                    } else {
                        -size[2]
                    },
                ];
                let w = tri_weights(deep, v[0], v[1], v[2]);
                let mut q_loc = [0.0; 3];
                for j in 0..3 {
                    q_loc[j] = w[0] * v[0][j] + w[1] * v[1][j] + w[2] * v[2][j];
                }
                let dist = best_gap - rt;
                let cpos = add(mat_vec(mat, q_loc), pos);
                con.push(pre(dist, add_scl(cpos, nrm, -(rt + dist / 2.0)), nrm));
            }
        }
    } else {
        // An edge axis: box edge along best_a against triangle edge best_k.
        let dist = best_gap - rt;
        if dist <= margin {
            let a = best_a;
            let b = (a + 1) % 3;
            let c = (a + 2) % 3;
            let sb = if best_axis[b] >= 0.0 { 1.0 } else { -1.0 };
            let sc = if best_axis[c] >= 0.0 { 1.0 } else { -1.0 };
            let (mut be0, mut be1) = ([0.0; 3], [0.0; 3]);
            be0[a] = -size[a];
            be1[a] = size[a];
            be0[b] = sb * size[b];
            be1[b] = sb * size[b];
            be0[c] = sc * size[c];
            be1[c] = sc * size[c];
            let te0 = v[(best_k + 1) % 3];
            let te1 = v[(best_k + 2) % 3];
            let (nseg, w) = seg_weights(be0, be1, te0, te1);
            let ts = if nseg == 2 { (w[1] + w[3]) / 2.0 } else { w[1] };
            let mut q_loc = [0.0; 3];
            for j in 0..3 {
                q_loc[j] = te0[j] + ts * (te1[j] - te0[j]);
            }
            let cpos = add(mat_vec(mat, q_loc), pos);
            con.push(pre(dist, add_scl(cpos, nrm, -(rt + dist / 2.0)), nrm));
        }
    }
    con
}

/// `triClosest`: the point of the triangle (0, u1, u2) closest to p.
fn tri_closest(p: V3, u1: V3, u2: V3) -> V3 {
    let w = tri_weights(p, [0.0; 3], u1, u2);
    let mut q = [0.0; 3];
    for j in 0..3 {
        q[j] = w[1] * u1[j] + w[2] * u2[j];
    }
    q
}

/// `capsuleContact`: a contact at point p of the capsule's axis, given
/// relative to t1.
fn capsule_contact(dist: f64, p: V3, nrm: V3, radius: f64, t1: V3) -> Pre {
    pre(dist, add(add_scl(p, nrm, radius + dist / 2.0), t1), nrm)
}

/// `segTouchesTri`: segment (a, b) touches or pierces triangle (c, e,
/// v), within rounding; `edge_dst` is its distance to the shared edge.
#[allow(clippy::too_many_arguments)]
fn seg_touches_tri(
    a: V3,
    b: V3,
    ab: V3,
    c: V3,
    e: V3,
    v: V3,
    edge_dst: f64,
    touch_rel: f64,
    pareps: f64,
) -> bool {
    let u1 = sub(e, c);
    let u2 = sub(v, c);
    let la = sub(a, c);
    let lb = sub(b, c);
    let uu1 = dot(u1, u1);
    let uu2 = dot(u2, u2);
    let mut nh = cross(u1, u2);
    let n2 = dot(nh, nh);
    if n2 <= pareps * uu1 * uu2 {
        return false;
    }
    let la2 = dot(la, la);
    let lb2 = dot(lb, lb);
    let umax = mx(uu1, uu2);
    let lmax = mx(la2, lb2);
    let scale2 = mx(umax, lmax);
    let touch = touch_rel * scale2.sqrt();
    if edge_dst <= touch {
        return true;
    }
    nh = scl(nh, 1.0 / n2.sqrt());
    let d1 = dot(nh, la);
    let d2 = dot(nh, lb);
    if mn(d1, d2) > touch || mx(d1, d2) < -touch {
        return false;
    }
    let touch2 = touch * touch;
    // Crossing the plane inside the triangle.
    if d1 * d2 < 0.0 {
        let x = add_scl(la, ab, d1 / (d1 - d2));
        let qx = tri_closest(x, u1, u2);
        let dx = sub(x, qx);
        if dot(dx, dx) <= touch2 {
            return true;
        }
    }
    // The segment's ends near the plane.
    for (di, end) in [(d1, la), (d2, lb)] {
        if di.abs() <= touch {
            let q = tri_closest(end, u1, u2);
            let dif = sub(q, end);
            if dot(dif, dif) <= touch2 {
                return true;
            }
        }
    }
    // The neighbour's other two edges against the segment.
    for ec in [[0.0; 3], u1] {
        let (n, w) = seg_weights(la, lb, ec, u2);
        for r in 0..n {
            let p = add_scl(la, ab, w[2 * r]);
            let mut q = [0.0; 3];
            for j in 0..3 {
                q[j] = ec[j] + w[2 * r + 1] * (u2[j] - ec[j]);
            }
            let dif = sub(q, p);
            if dot(dif, dif) <= touch2 {
                return true;
            }
        }
    }
    false
}

/// `capsuleTriangle`: a capsule against a triangle of radius `rt`;
/// `nbr` as for the box, bit k of `nbr_active` set when the triangle
/// across edge k is active against this geom, of `edge_own` when this
/// triangle owns that edge.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn capsule_triangle(
    margin: f64,
    pos: V3,
    mat: &M3,
    size: V3,
    t1: V3,
    t2: V3,
    t3: V3,
    rt: f64,
    nbr: [Option<V3>; 3],
    edge_own: u32,
    nbr_active: u32,
) -> Vec<Pre> {
    let touch_rel = 1e-12;
    let pareps = 1e-16;
    let edgebias = 1e-6;

    // Relative to t1.
    let radius = size[0];
    let len = size[1];
    let rbound = radius + rt + margin;
    let axis = [mat[2], mat[5], mat[8]];
    let rel = sub(pos, t1);
    let a = add_scl(rel, axis, -len);
    let b = add_scl(rel, axis, len);
    let ab = sub(b, a);
    let u0 = [0.0; 3];
    let u1 = sub(t2, t1);
    let u2 = sub(t3, t1);
    let vert = [u0, u1, u2];

    let uu1 = dot(u1, u1);
    let uu2 = dot(u2, u2);
    let scale2 = mx(mx(uu1, uu2), mx(dot(a, a), dot(b, b)));
    let touch = touch_rel * scale2.sqrt();

    // The triangle's plane and the slab around it.
    let mut nh = cross(u1, u2);
    let n2 = dot(nh, nh);
    let valid_tri = n2 > pareps * uu1 * uu2;
    let (mut d1, mut d2) = (0.0, 0.0);
    if valid_tri {
        nh = scl(nh, 1.0 / n2.sqrt());
        d1 = dot(nh, a);
        d2 = dot(nh, b);
        if mn(d1, d2) > rbound || mx(d1, d2) < -rbound {
            return Vec::new();
        }
    }
    let ab2 = dot(ab, ab);
    let is_seg = ab2 > MINVAL;

    // Does the axis cross the triangle's interior?
    let mut regime2 = false;
    let mut p_touch = a;
    if valid_tri && is_seg && d1 * d2 < 0.0 {
        let x = add_scl(a, ab, d1 / (d1 - d2));
        let qx = tri_closest(x, u1, u2);
        let dx = sub(x, qx);
        if dot(dx, dx) <= touch * touch {
            regime2 = true;
            p_touch = x;
        }
    }

    // Regime 1: closest features of separated cores; the first feature
    // touching within rounding is regime 2's witness.
    let mut con: Vec<Pre> = Vec::new();
    if !regime2 {
        let range = mx(rbound, touch);
        let range2 = range * range;
        let ends = [a, b];
        for end in ends.iter().take(if is_seg { 2 } else { 1 }) {
            let q = tri_closest(*end, u1, u2);
            let mut dif = sub(q, *end);
            if dot(dif, dif) > range2 {
                continue;
            }
            let dst = normalize(&mut dif);
            if dst <= touch && valid_tri {
                regime2 = true;
                p_touch = *end;
                break;
            }
            if dst <= rbound && con.len() < MAXCONPAIR {
                con.push(capsule_contact(dst - radius - rt, *end, dif, radius, t1));
            }
        }
        // The triangle's vertices and edges against the open shaft.
        if is_seg && !regime2 {
            for vi in &vert {
                let mut vec = sub(*vi, a);
                let t = dot(vec, ab) / ab2;
                if t <= MINVAL || t >= 1.0 - MINVAL {
                    continue;
                }
                let closest = add_scl(a, ab, t);
                vec = sub(*vi, closest);
                if dot(vec, vec) > range2 {
                    continue;
                }
                let dst = normalize(&mut vec);
                if dst <= touch && valid_tri {
                    regime2 = true;
                    p_touch = closest;
                    break;
                }
                if dst > rbound || con.len() >= MAXCONPAIR {
                    continue;
                }
                let mut cpos = add(closest, *vi);
                cpos = add_scl(cpos, vec, radius - rt);
                cpos = scl(cpos, 0.5);
                cpos = add(cpos, t1);
                con.push(pre(dst - radius - rt, cpos, vec));
            }
            for k in 0..3 {
                if regime2 {
                    break;
                }
                let c = vert[(k + 1) % 3];
                let e = vert[(k + 2) % 3];
                let (n, w) = seg_weights(a, b, c, e);
                if n != 1
                    || w[0] <= MINVAL
                    || w[0] >= 1.0 - MINVAL
                    || w[1] <= MINVAL
                    || w[1] >= 1.0 - MINVAL
                {
                    continue;
                }
                let p = add_scl(a, ab, w[0]);
                let mut q = [0.0; 3];
                for j in 0..3 {
                    q[j] = c[j] + w[1] * (e[j] - c[j]);
                }
                let mut dif = sub(q, p);
                if dot(dif, dif) > range2 {
                    continue;
                }
                let dst = normalize(&mut dif);
                if dst <= touch && valid_tri {
                    regime2 = true;
                    p_touch = p;
                    break;
                }
                if dst > rbound || con.len() >= MAXCONPAIR {
                    continue;
                }
                // Each active interior edge once: on its owner, and not
                // when the axis crosses or touches the neighbour.
                if let Some(nb) = nbr[k] {
                    if nbr_active & (1 << k) != 0 {
                        if edge_own & (1 << k) == 0 {
                            continue;
                        }
                        let vnbr = sub(nb, t1);
                        if seg_touches_tri(a, b, ab, c, e, vnbr, dst, touch_rel, pareps) {
                            continue;
                        }
                    }
                }
                let mut cpos = add(p, q);
                cpos = add_scl(cpos, dif, radius - rt);
                cpos = scl(cpos, 0.5);
                cpos = add(cpos, t1);
                con.push(pre(dst - radius - rt, cpos, dif));
            }
        }
        if !regime2 {
            return con;
        }
        con.clear();
    }

    // Regime 2: the least translation over the triangle's normal and its
    // boundary edges' axes.
    let depth_pos = mx(d1, d2);
    let depth_neg = -mn(d1, d2);
    let mut best_depth;
    let mut nrm;
    let near_end;
    if depth_neg <= depth_pos {
        best_depth = depth_neg;
        nrm = scl(nh, -1.0);
        near_end = if d1 <= d2 { 0 } else { 1 };
    } else {
        best_depth = depth_pos;
        nrm = nh;
        near_end = if d1 >= d2 { 0 } else { 1 };
    }
    let mut win_edge: Option<usize> = None;
    let face_depth = best_depth;
    if is_seg {
        for k in 0..3 {
            if nbr[k].is_some() {
                continue;
            }
            let c = vert[(k + 1) % 3];
            let e = vert[(k + 2) % 3];
            let opp = vert[k];
            let ed = sub(e, c);
            let mut ax = cross(ab, ed);
            let ax2 = dot(ax, ax);
            if ax2 <= pareps * ab2 * dot(ed, ed) {
                continue;
            }
            ax = scl(ax, 1.0 / ax2.sqrt());
            let oc = sub(opp, c);
            if dot(ax, oc) < 0.0 {
                ax = scl(ax, -1.0);
            }
            let s_max = mx(dot(ax, a), dot(ax, b));
            let t_min = mn(dot(ax, u0), mn(dot(ax, u1), dot(ax, u2)));
            let dk = s_max - t_min;
            let bias = if dot(ax, nh).abs() > 0.99 {
                0.05
            } else {
                edgebias
            };
            if dk < face_depth - mx(bias * face_depth.abs(), touch) && dk < best_depth {
                best_depth = dk;
                nrm = ax;
                win_edge = Some(k);
            }
        }
    }

    // A coplanar exit along the normal: the end caps that project onto the
    // triangle, or the witness when neither does.
    let dist = -best_depth - radius - rt;
    if win_edge.is_none() && (d1 - d2).abs() <= touch {
        if dist <= margin {
            let ends = [a, b];
            let mut nend = 0;
            for end in ends.iter().take(if is_seg { 2 } else { 1 }) {
                let q = tri_closest(*end, u1, u2);
                let mut dif = sub(q, *end);
                dif = add_scl(dif, nh, -dot(dif, nh));
                if dot(dif, dif) <= touch * touch && con.len() < MAXCONPAIR {
                    con.push(capsule_contact(dist, *end, nrm, radius, t1));
                    nend += 1;
                }
            }
            if nend == 0 && con.len() < MAXCONPAIR {
                con.push(capsule_contact(dist, p_touch, nrm, radius, t1));
            }
        }
        return con;
    }

    // The witness on the capsule's axis.
    let p = if let Some(we) = win_edge {
        let c = vert[(we + 1) % 3];
        let e = vert[(we + 2) % 3];
        let (n, w) = seg_weights(a, b, c, e);
        let s = if n == 2 { (w[0] + w[2]) / 2.0 } else { w[0] };
        add_scl(a, ab, s)
    } else if near_end == 0 {
        a
    } else {
        b
    };
    if dist <= margin && con.len() < MAXCONPAIR {
        con.push(capsule_contact(dist, p, nrm, radius, t1));
    }
    // Leaving along the normal, the other end cap is kept if it lies on
    // the valid side.
    if win_edge.is_none() && is_seg && con.len() < MAXCONPAIR {
        let other = if near_end == 0 { b } else { a };
        let q = tri_closest(other, u1, u2);
        let mut dif = sub(q, other);
        let dst = normalize(&mut dif);
        if dst <= touch {
            dif = nrm;
        }
        if dst <= rbound && dot(dif, nrm) > 0.0 {
            con.push(capsule_contact(dst - radius - rt, other, dif, radius, t1));
        }
    }
    con
}

type Tri = [V3; 3];

/// The edges of a tetrahedron (`tetEdge`).
const TET_EDGE: [[usize; 2]; 6] = [[0, 1], [0, 2], [0, 3], [1, 2], [1, 3], [2, 3]];

/// `tetFaces`: the outward unit normals and offsets of tetrahedron `v`'s
/// faces, face i opposite vertex i; none when it is (nearly) flat.
fn tet_faces(v: &[V3; 4]) -> Option<([V3; 4], [f64; 4])> {
    const FLAT: f64 = 1e-6;
    let e1 = sub(v[1], v[0]);
    let e2 = sub(v[2], v[0]);
    let e3 = sub(v[3], v[0]);
    let vol6 = dot(cross(e1, e2), e3);
    if vol6.abs() <= FLAT * norm(e1) * norm(e2) * norm(e3) {
        return None;
    }
    let (mut nrm, mut off) = ([[0.0; 3]; 4], [0.0; 4]);
    for i in 0..4 {
        let a = v[(i + 1) % 4];
        let ab = sub(v[(i + 2) % 4], a);
        let ac = sub(v[(i + 3) % 4], a);
        let ai = sub(v[i], a);
        nrm[i] = cross(ab, ac);
        normalize(&mut nrm[i]);
        if dot(nrm[i], ai) > 0.0 {
            nrm[i] = scl(nrm[i], -1.0);
        }
        off[i] = dot(nrm[i], a);
    }
    Some((nrm, off))
}

/// `segTriangle`: the closest points of segment AB and triangle `t`, taken
/// not to cross: the squared distance, the two points and the triangle's
/// feature whose normal is exact (1 its interior, 2 + i the interior of
/// edge i, 0 neither).
fn seg_triangle(a: V3, b: V3, t: &Tri) -> (f64, V3, V3, usize) {
    let mut best = (MAXVAL, [0.0; 3], [0.0; 3], 0);
    let ab = sub(b, a);
    // The segment's ends, one for a sphere.
    let point = ab[0] == 0.0 && ab[1] == 0.0 && ab[2] == 0.0;
    for end in [a, b].into_iter().take(if point { 1 } else { 2 }) {
        let w = tri_weights(end, t[0], t[1], t[2]);
        let mut y = [0.0; 3];
        for k in 0..3 {
            y[k] = w[0] * t[0][k] + w[1] * t[1][k] + w[2] * t[2][k];
        }
        let dif = sub(y, end);
        let dist2 = dot(dif, dif);
        if dist2 < best.0 {
            best = (
                dist2,
                end,
                y,
                (w[0] > 0.0 && w[1] > 0.0 && w[2] > 0.0) as usize,
            );
        }
    }
    if point {
        return best;
    }
    // The segment against the triangle's edges.
    for i in 0..3 {
        let (c, e) = (t[i], t[(i + 1) % 3]);
        let (n, w) = seg_weights(a, b, c, e);
        for j in 0..n {
            let x = add_scl(a, ab, w[2 * j]);
            let mut y = [0.0; 3];
            for k in 0..3 {
                y[k] = c[k] + w[2 * j + 1] * (e[k] - c[k]);
            }
            let dif = sub(y, x);
            let dist2 = dot(dif, dif);
            if dist2 < best.0 {
                let interior = n == 1 && w[0] > 0.0 && w[0] < 1.0 && w[1] > 0.0 && w[1] < 1.0;
                best = (dist2, x, y, if interior { 2 + i } else { 0 });
            }
        }
    }
    best
}

/// `tetSepAxis`: the least translation of segment AB out of tetrahedron
/// `v` over the separating axes (the face normals, and AB crossed with the
/// edges): the depth, the axis from the segment to the tetrahedron, and the
/// edge of a crossed axis.
fn tet_sep_axis(
    a: V3,
    b: V3,
    v: &[V3; 4],
    fnrm: &[V3; 4],
    sa: &[f64; 4],
    sb: &[f64; 4],
) -> (f64, V3, Option<usize>) {
    let mut depth = MAXVAL;
    let mut nrm = [0.0; 3];
    let mut edge = None;
    let ab = sub(b, a);
    for i in 0..4 {
        let depth_i = -mn(sa[i], sb[i]);
        if depth_i < depth {
            depth = depth_i;
            nrm = scl(fnrm[i], -1.0);
        }
    }
    for (k, te) in TET_EDGE.iter().enumerate() {
        let e = sub(v[te[1]], v[te[0]]);
        let mut axis = cross(ab, e);
        let norm2 = dot(axis, axis);
        // (Nearly) parallel pairs are covered by the face normals.
        if norm2 <= MINVAL * dot(ab, ab) * dot(e, e) {
            continue;
        }
        axis = scl(axis, 1.0 / norm2.sqrt());
        let (proja, projb) = (dot(axis, a), dot(axis, b));
        let (smin, smax) = (mn(proja, projb), mx(proja, projb));
        let (mut tmin, mut tmax) = (MAXVAL, -MAXVAL);
        for p in v {
            let proj = dot(axis, *p);
            tmin = mn(tmin, proj);
            tmax = mx(tmax, proj);
        }
        if tmax - smin < depth {
            depth = tmax - smin;
            nrm = scl(axis, -1.0);
            edge = Some(k);
        }
        if smax - tmin < depth {
            depth = smax - tmin;
            nrm = axis;
            edge = Some(k);
        }
    }
    (depth, nrm, edge)
}

/// `capsuleTetrahedron`: a capsule (segment `pa` `pb` of radius `r`, a
/// sphere when they coincide) against a tetrahedron of radius `rt`; `Err`
/// when the tetrahedron is degenerate.
pub(super) fn capsule_tetrahedron(
    margin: f64,
    pa: V3,
    pb: V3,
    r: f64,
    vert: &[V3; 4],
    rt: f64,
) -> Result<Option<Pre>, ()> {
    const TOUCH: f64 = 1e-12;
    // Relative to the first vertex.
    let v = [
        sub(vert[0], vert[0]),
        sub(vert[1], vert[0]),
        sub(vert[2], vert[0]),
        sub(vert[3], vert[0]),
    ];
    let a = sub(pa, vert[0]);
    let b = sub(pb, vert[0]);
    let (fnrm, foff) = tet_faces(&v).ok_or(())?;

    // The ends' signed distances to the faces; AB clipped to the solid.
    let (mut sa, mut sb) = ([0.0; 4], [0.0; 4]);
    let (mut t0, mut t1) = (0.0, 1.0);
    for i in 0..4 {
        sa[i] = dot(fnrm[i], a) - foff[i];
        sb[i] = dot(fnrm[i], b) - foff[i];
        if sa[i] > 0.0 && sb[i] > 0.0 {
            t0 = 1.0;
            t1 = 0.0;
        } else if sa[i] > 0.0 {
            t0 = mx(t0, sa[i] / (sa[i] - sb[i]));
        } else if sb[i] > 0.0 {
            t1 = mn(t1, sa[i] / (sa[i] - sb[i]));
        }
    }

    let dist;
    let mut nrm;
    let mut p = a;
    let ab = sub(b, a);
    if t0 > t1 {
        // Apart: the closest points over the faces the segment is not
        // wholly on the inner side of.
        let (mut dist2, mut q, mut face, mut feature) = (MAXVAL, [0.0; 3], 0, 0);
        for i in 0..4 {
            if sa[i] <= 0.0 && sb[i] <= 0.0 {
                continue;
            }
            let t = [v[(i + 1) % 4], v[(i + 2) % 4], v[(i + 3) % 4]];
            let (di2, pi, qi, fi) = seg_triangle(a, b, &t);
            if di2 < dist2 {
                dist2 = di2;
                face = i;
                feature = fi;
                p = pi;
                q = qi;
            }
        }
        dist = dist2.sqrt();
        if feature == 1 {
            // Inside the face: its normal.
            nrm = scl(fnrm[face], -1.0);
        } else if feature > 1 {
            // Inside an edge and the segment: their cross product, towards
            // the centroid.
            let j = feature - 2;
            let c = v[(face + 1 + j) % 4];
            let e = v[(face + 1 + (j + 1) % 3) % 4];
            nrm = cross(ab, sub(e, c));
            normalize(&mut nrm);
            let mut cen = [0.0; 3];
            for k in 0..3 {
                cen[k] = (v[0][k] + v[1][k] + v[2][k] + v[3][k]) / 4.0 - q[k];
            }
            if dot(nrm, cen) < 0.0 {
                nrm = scl(nrm, -1.0);
            }
        } else {
            // A vertex or an end: the direction between the points, unless
            // they are within rounding of each other.
            let scale2 = mx(
                mx(dot(v[1], v[1]), dot(v[2], v[2])),
                mx(dot(v[3], v[3]), mx(dot(a, a), dot(b, b))),
            );
            if dist2 > TOUCH * TOUCH * scale2 {
                nrm = scl(sub(q, p), 1.0 / dist);
            } else {
                nrm = tet_sep_axis(a, b, &v, &fnrm, &sa, &sb).1;
            }
        }
    } else {
        // Crossing: the least translation over the separating axes.
        let (depth, n, edge) = tet_sep_axis(a, b, &v, &fnrm, &sa, &sb);
        dist = -depth;
        nrm = n;
        if let Some(k) = edge {
            let (n, w) = seg_weights(a, b, v[TET_EDGE[k][0]], v[TET_EDGE[k][1]]);
            p = add_scl(a, ab, if n == 2 { (w[0] + w[2]) / 2.0 } else { w[0] });
        } else {
            let (da, db) = (dot(nrm, a), dot(nrm, b));
            p = if da > db {
                a
            } else if db > da {
                b
            } else {
                add_scl(a, ab, (t0 + t1) / 2.0)
            };
        }
    }

    let cd = dist - r - rt;
    if cd >= margin {
        return Ok(None);
    }
    let pos = add(add_scl(p, nrm, r + cd / 2.0), vert[0]);
    Ok(Some(pre(cd, pos, nrm)))
}

/// `clipPolyRect2D`: the centroid of a polygon cut to
/// `[-sa, sa] x [-sb, sb]`, if anything is left.
fn clip_poly_rect(poly: &[[f64; 2]], sa: f64, sb: f64) -> Option<[f64; 2]> {
    let mut cur: Vec<[f64; 2]> = poly.to_vec();
    for (ax, lim) in [sa, sb].into_iter().enumerate() {
        for s in [-1.0, 1.0] {
            if cur.is_empty() {
                break;
            }
            let n = cur.len();
            let mut nxt: Vec<[f64; 2]> = Vec::new();
            for i in 0..n {
                if nxt.len() >= 8 {
                    break;
                }
                let j = (i + 1) % n;
                let d0 = s * cur[i][ax] - lim;
                let d1 = s * cur[j][ax] - lim;
                if d0 <= 0.0 {
                    nxt.push(cur[i]);
                }
                if ((d0 < 0.0 && d1 > 0.0) || (d0 > 0.0 && d1 < 0.0)) && nxt.len() < 8 {
                    let t = d0 / (d0 - d1);
                    nxt.push([
                        cur[i][0] + t * (cur[j][0] - cur[i][0]),
                        cur[i][1] + t * (cur[j][1] - cur[i][1]),
                    ]);
                }
            }
            cur = nxt;
        }
    }
    if cur.is_empty() {
        return None;
    }
    let mut out = [0.0; 2];
    for p in &cur {
        out[0] += p[0];
        out[1] += p[1];
    }
    out[0] /= cur.len() as f64;
    out[1] /= cur.len() as f64;
    Some(out)
}

/// The part `[s0, s1]` of `p0 + s dp` inside a rectangle, empty when
/// `s0 > s1`.
fn clip_seg_rect(p0: [f64; 2], dp: [f64; 2], lim: [f64; 2]) -> (f64, f64) {
    let (mut s0, mut s1) = (0.0, 1.0);
    for ax in 0..2 {
        for sg in [-1.0, 1.0] {
            if s0 > s1 {
                return (s0, s1);
            }
            clip_param(lim[ax] - sg * p0[ax], sg * dp[ax], &mut s0, &mut s1);
        }
    }
    (s0, s1)
}

/// `[s0, s1]` cut to `den s <= num`.
fn clip_param(num: f64, den: f64, s0: &mut f64, s1: &mut f64) {
    if den.abs() <= MINVAL {
        if num < 0.0 {
            *s0 = 1.0;
            *s1 = 0.0;
        }
    } else if den > 0.0 {
        *s1 = mn(*s1, num / den);
    } else {
        *s0 = mx(*s0, num / den);
    }
}

/// The outward normal, off axis `n`, of the plane through edge k of
/// triangle `tri` (opposite its vertex k), and a point of it.
fn side_plane(tri: &Tri, k: usize, n: V3) -> (V3, V3) {
    let pnt = tri[(k + 1) % 3];
    let edge = sub(tri[(k + 2) % 3], pnt);
    let opp = sub(tri[k], pnt);
    let mut side = cross(edge, n);
    if dot(side, opp) > 0.0 {
        side = cross(n, edge);
    }
    (side, pnt)
}

/// `boxTetrahedron`: a box against a tetrahedron of radius `rt`; `Err`
/// when the tetrahedron is degenerate.
pub(super) fn box_tetrahedron(
    margin: f64,
    pos: V3,
    mat: &M3,
    size: V3,
    vert: &[V3; 4],
    rt: f64,
) -> Result<Option<Pre>, ()> {
    const TOUCH_REL: f64 = 1e-12;
    const PAREPS: f64 = 1e-16;
    const EDGEBIAS: f64 = 1e-6;
    let pad = margin + rt;
    // A contact given in the box's frame.
    let contact = |dist: f64, nloc: V3, ploc: V3| {
        Ok(Some(pre(
            dist,
            add(mat_vec(mat, ploc), pos),
            mat_vec(mat, nloc),
        )))
    };
    let clamp = |p: V3| {
        [
            clip(p[0], -size[0], size[0]),
            clip(p[1], -size[1], size[1]),
            clip(p[2], -size[2], size[2]),
        ]
    };
    let mut v = [[0.0; 3]; 4];
    for i in 0..4 {
        v[i] = mat_t_vec(mat, sub(vert[i], pos));
    }

    // 1. The box's faces.
    let mut best_gap = -MAXVAL;
    let mut best_nrm = [0.0; 3];
    let mut best_kind = 0;
    let (mut best_vi, mut best_fi, mut best_j, mut best_k) = (0, 0, 0, 0);
    let (mut tmin_ax, mut tmax_ax) = ([0.0; 3], [0.0; 3]);
    for j in 0..3 {
        let (mut imin, mut imax) = (0, 0);
        let (mut vmin, mut vmax) = (v[0][j], v[0][j]);
        for i in 1..4 {
            if v[i][j] < vmin {
                vmin = v[i][j];
                imin = i;
            }
            if v[i][j] > vmax {
                vmax = v[i][j];
                imax = i;
            }
        }
        tmin_ax[j] = vmin;
        tmax_ax[j] = vmax;
        let gpos = vmin - size[j];
        let gneg = -vmax - size[j];
        if gpos >= pad || gneg >= pad {
            return Ok(None);
        }
        if gpos > best_gap {
            best_gap = gpos;
            best_nrm = [0.0; 3];
            best_nrm[j] = 1.0;
            best_j = j;
            best_vi = imin;
        }
        if gneg > best_gap {
            best_gap = gneg;
            best_nrm = [0.0; 3];
            best_nrm[j] = -1.0;
            best_j = j;
            best_vi = imax;
        }
    }
    let mut scale2 = size[0] * size[0] + size[1] * size[1] + size[2] * size[2];
    for p in &v {
        scale2 = mx(scale2, dot(*p, *p));
    }
    let touch = TOUCH_REL * scale2.sqrt();

    // 2. The vertex closest to the box, if the solid lies beyond it.
    let mut vert_bi = None;
    let mut vert_bd2 = MAXVAL;
    let mut vert_bp = [0.0; 3];
    let mut vd2 = [0.0; 4];
    let mut any_inside = false;
    for i in 0..4 {
        let p = clamp(v[i]);
        let dd = sub(v[i], p);
        let dist2 = dd[0] * dd[0] + dd[1] * dd[1] + dd[2] * dd[2];
        vd2[i] = dist2;
        if dist2 <= touch * touch {
            any_inside = true;
        }
        if dist2 < vert_bd2 {
            vert_bd2 = dist2;
            vert_bi = Some(i);
            vert_bp = p;
        }
    }
    if let (false, Some(bi)) = (any_inside, vert_bi) {
        let dif = sub(v[bi], vert_bp);
        let d = vert_bd2.sqrt();
        let eps = touch * d;
        if (0..4).all(|i| i == bi || !(dot(sub(v[i], v[bi]), dif) < -eps)) {
            let dist = d - rt;
            if dist >= margin {
                return Ok(None);
            }
            let nloc = [dif[0] / d, dif[1] / d, dif[2] / d];
            // Tied vertices averaged.
            let mut pavg = vert_bp;
            let tie_d2 = touch * (2.0 * d + touch);
            let mut ntie = 1;
            for i in 0..4 {
                if i == bi || vd2[i] - vert_bd2 > tie_d2 {
                    continue;
                }
                pavg = add(pavg, clamp(v[i]));
                ntie += 1;
            }
            if ntie > 1 {
                pavg = scl(pavg, 1.0 / ntie as f64);
            }
            return contact(dist, nloc, add_scl(pavg, nloc, dist / 2.0));
        }
    }

    // 3. The tetrahedron's faces.
    let (fnrm, foff) = tet_faces(&v).ok_or(())?;
    let mut rbox = [0.0; 4];
    for i in 0..4 {
        rbox[i] =
            fnrm[i][0].abs() * size[0] + fnrm[i][1].abs() * size[1] + fnrm[i][2].abs() * size[2];
        let gap = -foff[i] - rbox[i];
        if gap >= pad {
            return Ok(None);
        }
        if gap > best_gap {
            best_gap = gap;
            best_nrm = scl(fnrm[i], -1.0);
            best_kind = 1;
            best_fi = i;
        }
    }
    let best_face_gap = best_gap;

    // 4. The box's axes crossed with the tetrahedron's edges.
    for (k, te) in TET_EDGE.iter().enumerate() {
        let e = sub(v[te[1]], v[te[0]]);
        let e2 = dot(e, e);
        for j in 0..3 {
            let (a, b) = ((j + 1) % 3, (j + 2) % 3);
            let axa = -e[b];
            let axb = e[a];
            let n2 = axa * axa + axb * axb;
            if n2 <= PAREPS * e2 {
                continue;
            }
            let rb_raw = axa.abs() * size[a] + axb.abs() * size[b];
            let mut tmin = axa * v[0][a] + axb * v[0][b];
            let mut tmax = tmin;
            for p in &v[1..] {
                let proj = axa * p[a] + axb * p[b];
                if proj < tmin {
                    tmin = proj;
                }
                if proj > tmax {
                    tmax = proj;
                }
            }
            let gpos_raw = tmin - rb_raw;
            let gneg_raw = -tmax - rb_raw;
            let gmax_raw = mx(gpos_raw, gneg_raw);
            let mut thresh = if best_kind != 2 && best_face_gap < 0.0 {
                best_gap + EDGEBIAS * (-best_face_gap)
            } else {
                best_gap
            };
            let check = mn(thresh, pad);
            if check > 0.0 {
                if gmax_raw <= 0.0 || gmax_raw * gmax_raw < check * check * n2 {
                    continue;
                }
            } else if gmax_raw < 0.0 && gmax_raw * gmax_raw > check * check * n2 {
                continue;
            }
            let inv = 1.0 / n2.sqrt();
            let gpos = gpos_raw * inv;
            let gneg = gneg_raw * inv;
            if gpos >= pad || gneg >= pad {
                return Ok(None);
            }
            if gpos > thresh {
                best_gap = gpos;
                best_nrm[j] = 0.0;
                best_nrm[a] = axa * inv;
                best_nrm[b] = axb * inv;
                best_kind = 2;
                best_j = j;
                best_k = k;
                thresh = best_gap;
            }
            if gneg > thresh {
                best_gap = gneg;
                best_nrm[j] = 0.0;
                best_nrm[a] = -axa * inv;
                best_nrm[b] = -axb * inv;
                best_kind = 2;
                best_j = j;
                best_k = k;
            }
        }
    }

    // The vertices tied on the winning box face, in that face's axes.
    let (fa, fb) = ((best_j + 1) % 3, (best_j + 2) % 3);
    let s = best_nrm[best_j];
    let minval = s * v[best_vi][best_j];
    let tied: Vec<[f64; 2]> = v
        .iter()
        .filter(|p| s * p[best_j] <= minval + touch)
        .map(|p| [p[fa], p[fb]])
        .collect();

    // 5. Cores apart within the pad: the closest pair.
    if best_gap > 0.0 {
        if best_kind == 0 {
            let cen = match tied.len() {
                1 | 4 => (v[best_vi][fa].abs() <= size[fa] && v[best_vi][fb].abs() <= size[fb])
                    .then(|| [v[best_vi][fa], v[best_vi][fb]]),
                2 => {
                    let dp = [tied[1][0] - tied[0][0], tied[1][1] - tied[0][1]];
                    let (s0, s1) = clip_seg_rect(tied[0], dp, [size[fa], size[fb]]);
                    (s0 <= s1).then(|| {
                        let tm = (s0 + s1) / 2.0;
                        [tied[0][0] + tm * dp[0], tied[0][1] + tm * dp[1]]
                    })
                }
                3 => clip_poly_rect(&tied, size[fa], size[fb]),
                _ => None,
            };
            if let Some(cen) = cen {
                let dist = best_gap - rt;
                if dist >= margin {
                    return Ok(None);
                }
                let mut pb = [0.0; 3];
                pb[best_j] = s * size[best_j];
                pb[fa] = cen[0];
                pb[fb] = cen[1];
                return contact(dist, best_nrm, add_scl(pb, best_nrm, dist / 2.0));
            }
        }
        let pad2 = pad * pad;
        let mut have_cand = vert_bi.is_some() && vert_bd2 < pad2;
        let mut best_d2 = if have_cand { vert_bd2 } else { pad2 };
        let mut p_best = vert_bp;
        let mut q_best = if have_cand {
            v[vert_bi.unwrap()]
        } else {
            [0.0; 3]
        };

        // 5a. The box's deepest corner against each outer face.
        let mut kkt_found = false;
        for i in 0..4 {
            if kkt_found {
                break;
            }
            if rbox[i] <= foff[i] - touch {
                continue;
            }
            let mut corner = [0.0; 3];
            for k in 0..3 {
                corner[k] = if fnrm[i][k] >= 0.0 { -size[k] } else { size[k] };
            }
            let (t0, t1, t2) = (v[(i + 1) % 4], v[(i + 2) % 4], v[(i + 3) % 4]);
            let w = tri_weights(corner, t0, t1, t2);
            let mut q = [0.0; 3];
            for m in 0..3 {
                q[m] = w[0] * t0[m] + w[1] * t1[m] + w[2] * t2[m];
            }
            let dif = sub(q, corner);
            let d2 = dot(dif, dif);
            if d2 < best_d2 {
                best_d2 = d2;
                have_cand = true;
                p_best = corner;
                q_best = q;
            }
            if d2 > touch * touch {
                let d = d2.sqrt();
                let eps = touch * d;
                let ceps = TOUCH_REL * d;
                let ok = (0..3).all(|k| dif[k] * corner[k] >= -ceps * size[k])
                    && v.iter().all(|p| !(dot(sub(*p, q), dif) < -eps));
                if ok {
                    if d2 >= pad2 {
                        return Ok(None);
                    }
                    best_d2 = d2;
                    have_cand = true;
                    p_best = corner;
                    q_best = q;
                    kkt_found = true;
                }
            }
        }

        // 5b. The box's edges against the outer faces.
        if !kkt_found {
            for i in 0..4 {
                if rbox[i] <= foff[i] - touch {
                    continue;
                }
                let tri = [v[(i + 1) % 4], v[(i + 2) % 4], v[(i + 3) % 4]];
                for ax in 0..3 {
                    let (a, b) = ((ax + 1) % 3, (ax + 2) % 3);
                    let off = |x: f64, k: usize| {
                        if x < tmin_ax[k] {
                            tmin_ax[k] - x
                        } else if x > tmax_ax[k] {
                            x - tmax_ax[k]
                        } else {
                            0.0
                        }
                    };
                    for sa in [-1.0, 1.0] {
                        let ea = sa * size[a];
                        let da_gap = off(ea, a);
                        if da_gap * da_gap >= best_d2 {
                            continue;
                        }
                        for sb in [-1.0, 1.0] {
                            let eb = sb * size[b];
                            let db_gap = off(eb, b);
                            if da_gap * da_gap + db_gap * db_gap >= best_d2 {
                                continue;
                            }
                            let mut e0 = [0.0; 3];
                            e0[a] = ea;
                            e0[b] = eb;
                            let mut e1 = e0;
                            e0[ax] = -size[ax];
                            e1[ax] = size[ax];
                            let d0 = dot(fnrm[i], e0) - foff[i];
                            let d1 = dot(fnrm[i], e1) - foff[i];
                            if d0 <= 0.0 && d1 <= 0.0 {
                                continue;
                            }
                            let dmin = mn(d0, d1);
                            if dmin > 0.0 && dmin * dmin >= best_d2 {
                                continue;
                            }
                            let (di2, pi, qi, _) = seg_triangle(e0, e1, &tri);
                            if di2 < best_d2 {
                                best_d2 = di2;
                                have_cand = true;
                                p_best = pi;
                                q_best = qi;
                            }
                        }
                    }
                }
            }
        }
        if !have_cand {
            return Ok(None);
        }
        let d = best_d2.sqrt();
        let dist = d - rt;
        if dist >= margin {
            return Ok(None);
        }
        let nloc = if d > touch {
            scl(sub(q_best, p_best), 1.0 / d)
        } else {
            best_nrm
        };
        return contact(dist, nloc, add_scl(p_best, nloc, dist / 2.0));
    }

    // 6. Cores crossing: the depth and the middle of the witness.
    let dist = best_gap - rt;
    if dist >= margin {
        return Ok(None);
    }
    let ploc = if best_kind == 0 {
        let held = |p: [f64; 2]| {
            [
                clip(p[0], -size[fa], size[fa]),
                clip(p[1], -size[fb], size[fb]),
            ]
        };
        let deepest = held([v[best_vi][fa], v[best_vi][fb]]);
        let mut p_ref = [0.0; 3];
        p_ref[best_j] = if tied.len() == 1 {
            v[best_vi][best_j]
        } else {
            s * minval
        };
        let at = match tied.len() {
            2 => {
                let dp = [tied[1][0] - tied[0][0], tied[1][1] - tied[0][1]];
                let (t0, t1) = clip_seg_rect(tied[0], dp, [size[fa], size[fb]]);
                let tm = if t0 <= t1 { (t0 + t1) / 2.0 } else { 0.5 };
                held([tied[0][0] + tm * dp[0], tied[0][1] + tm * dp[1]])
            }
            3 => clip_poly_rect(&tied, size[fa], size[fb]).unwrap_or(deepest),
            _ => deepest,
        };
        p_ref[fa] = at[0];
        p_ref[fb] = at[1];
        add_scl(p_ref, best_nrm, -(rt + dist / 2.0))
    } else if best_kind == 1 {
        // The box's deepest feature: a corner, or an edge or face cut to
        // the tetrahedron's face.
        let toward = |k: usize| {
            if best_nrm[k] >= 0.0 {
                size[k]
            } else {
                -size[k]
            }
        };
        let flat = |k: usize| best_nrm[k].abs() <= TOUCH_REL;
        let corner = [toward(0), toward(1), toward(2)];
        let tri = [
            v[(best_fi + 1) % 4],
            v[(best_fi + 2) % 4],
            v[(best_fi + 3) % 4],
        ];
        let p_box = match (0..3).filter(|&k| flat(k)).count() {
            0 => corner,
            1 => {
                let zax = (0..3).find(|&k| flat(k)).unwrap();
                let (mut e0, mut e1) = (corner, corner);
                e0[zax] = -size[zax];
                e1[zax] = size[zax];
                let ed = sub(e1, e0);
                let (mut s0, mut s1) = (0.0, 1.0);
                for k in 0..3 {
                    if s0 > s1 {
                        break;
                    }
                    let (side, pnt) = side_plane(&tri, k, best_nrm);
                    clip_param(-dot(side, sub(e0, pnt)), dot(side, ed), &mut s0, &mut s1);
                }
                let tm = if s0 <= s1 { (s0 + s1) / 2.0 } else { 0.5 };
                add_scl(e0, ed, tm)
            }
            _ => {
                let fax = (0..2).find(|&k| !flat(k)).unwrap_or(2);
                let (a, b) = ((fax + 1) % 3, (fax + 2) % 3);
                let mut poly: Vec<V3> = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
                    .iter()
                    .map(|c| {
                        let mut p = [0.0; 3];
                        p[fax] = toward(fax);
                        p[a] = c[0] * size[a];
                        p[b] = c[1] * size[b];
                        p
                    })
                    .collect();
                for k in 0..3 {
                    if poly.is_empty() {
                        break;
                    }
                    let (side, pnt) = side_plane(&tri, k, best_nrm);
                    poly = clip_plane_slack(&poly, side, pnt, 0.0);
                }
                if poly.is_empty() {
                    corner
                } else {
                    let sum = poly.iter().fold([0.0; 3], |t, p| add(t, *p));
                    scl(sum, 1.0 / poly.len() as f64)
                }
            }
        };
        add_scl(p_box, best_nrm, dist / 2.0)
    } else {
        let mut be0 = [0.0; 3];
        be0[fa] = if best_nrm[fa] >= 0.0 {
            size[fa]
        } else {
            -size[fa]
        };
        be0[fb] = if best_nrm[fb] >= 0.0 {
            size[fb]
        } else {
            -size[fb]
        };
        let mut be1 = be0;
        be0[best_j] = -size[best_j];
        be1[best_j] = size[best_j];
        let (nw, w) = seg_weights(be0, be1, v[TET_EDGE[best_k][0]], v[TET_EDGE[best_k][1]]);
        let t = if nw == 2 { (w[0] + w[2]) / 2.0 } else { w[0] };
        let mut pb = be0;
        pb[best_j] = be0[best_j] + t * (be1[best_j] - be0[best_j]);
        add_scl(pb, best_nrm, dist / 2.0)
    };
    contact(dist, best_nrm, ploc)
}

/// `clipSegTriPrism`: segment (u, v) cut to the prism over triangle `tv`
/// (edges `te`, unit normal `nunit`); the midpoint of what is left.
fn clip_seg_tri_prism(
    u: V3,
    v: V3,
    tv: &Tri,
    te: &Tri,
    nunit: V3,
    touch: f64,
    pareps: f64,
) -> Option<V3> {
    let dir = sub(v, u);
    let dir2 = dot(dir, dir);
    let (mut t0, mut t1) = (0.0, 1.0);
    let mut k = 0;
    while k < 3 && t0 <= t1 {
        let en = cross(te[k], nunit);
        let rel = sub(u, tv[k]);
        let en2 = dot(en, en);
        let num = touch * en2.sqrt() - dot(en, rel);
        let den = dot(en, dir);
        if den * den <= pareps * en2 * dir2 {
            if num < 0.0 {
                return None;
            }
        } else if den > 0.0 {
            t1 = mn(t1, num / den);
        } else {
            t0 = mx(t0, num / den);
        }
        k += 1;
    }
    if t0 > t1 {
        return None;
    }
    Some(add_scl(u, dir, (t0 + t1) / 2.0))
}

/// `clipTriTriPrism`: triangle `sv` cut to the prism over triangle `tv`;
/// the area-weighted centroid of what is left, or the midpoint of its
/// farthest pair when it has no area.
fn clip_tri_tri_prism(
    sv: &Tri,
    tv: &Tri,
    te: &Tri,
    nunit: V3,
    touch: f64,
    scale: f64,
) -> Option<V3> {
    let mut cur: Vec<V3> = sv.to_vec();
    let mut k = 0;
    while k < 3 && !cur.is_empty() {
        let en = cross(te[k], nunit);
        let en_len = dot(en, en).sqrt();
        cur = clip_plane_slack(&cur, en, tv[k], touch * en_len);
        k += 1;
    }
    let npoly = cur.len();
    if npoly == 0 {
        return None;
    }
    if npoly == 1 {
        return Some(cur[0]);
    }
    if npoly == 2 {
        return Some([
            (cur[0][0] + cur[1][0]) / 2.0,
            (cur[0][1] + cur[1][1]) / 2.0,
            (cur[0][2] + cur[1][2]) / 2.0,
        ]);
    }
    let mut refp = [0.0; 3];
    for p in &cur {
        refp = add(refp, *p);
    }
    refp = scl(refp, 1.0 / npoly as f64);
    let mut area_sum = 0.0;
    let mut cen = [0.0; 3];
    for i in 0..npoly {
        let i1 = if i + 1 == npoly { 0 } else { i + 1 };
        let a = sub(cur[i], refp);
        let b = sub(cur[i1], refp);
        let cr = cross(a, b);
        let w = dot(cr, nunit).abs();
        area_sum += w;
        for c in 0..3 {
            cen[c] += w * (refp[c] + cur[i][c] + cur[i1][c]);
        }
    }
    if area_sum > 16.0 * scale * touch {
        return Some(scl(cen, 1.0 / (3.0 * area_sum)));
    }
    let mut best_d2 = -1.0;
    let (mut ia, mut ib) = (0, 0);
    for i in 0..npoly {
        for j in i + 1..npoly {
            let dif = sub(cur[j], cur[i]);
            let d2 = dot(dif, dif);
            if d2 > best_d2 {
                best_d2 = d2;
                ia = i;
                ib = j;
            }
        }
    }
    Some([
        (cur[ia][0] + cur[ib][0]) / 2.0,
        (cur[ia][1] + cur[ib][1]) / 2.0,
        (cur[ia][2] + cur[ib][2]) / 2.0,
    ])
}

/// `faceSupportWitness`: the vertices of the incident triangle `iv` that
/// support it along `nrm` (its least, or with `want_max` its most),
/// clipped onto the reference triangle: 1 and the witness when they
/// overlap it, 0 when outside, -1 when not finite.
#[allow(clippy::too_many_arguments)]
fn face_support_witness(
    nrm: V3,
    want_max: bool,
    iv: &Tri,
    rv: &Tri,
    re: &Tri,
    rnunit: V3,
    touch: f64,
    pareps: f64,
    scale: f64,
) -> (i32, V3) {
    let d = [dot(iv[0], nrm), dot(iv[1], nrm), dot(iv[2], nrm)];
    let mut tie: Vec<usize> = Vec::new();
    if want_max {
        let dmax = mx(d[0], mx(d[1], d[2]));
        for (i, di) in d.iter().enumerate() {
            if *di >= dmax - touch {
                tie.push(i);
            }
        }
    } else {
        let dmin = mn(d[0], mn(d[1], d[2]));
        for (i, di) in d.iter().enumerate() {
            if *di <= dmin + touch {
                tie.push(i);
            }
        }
    }
    let out = match tie.len() {
        0 => return (-1, [0.0; 3]),
        1 => {
            let touch2 = touch * touch;
            for k in 0..3 {
                let en = cross(re[k], rnunit);
                let rel = sub(iv[tie[0]], rv[k]);
                let val = dot(en, rel);
                if val > 0.0 && val * val > touch2 * dot(en, en) {
                    return (0, [0.0; 3]);
                }
            }
            Some(iv[tie[0]])
        }
        2 => clip_seg_tri_prism(iv[tie[0]], iv[tie[1]], rv, re, rnunit, touch, pareps),
        _ => clip_tri_tri_prism(iv, rv, re, rnunit, touch, scale),
    };
    match out {
        Some(p) => (1, p),
        None => (0, [0.0; 3]),
    }
}

/// `segSegClosest`: the closest points of segments (pa, pa + ea) and
/// (qc, qc + ec), `a` and `c` their squared lengths.
#[allow(clippy::many_single_char_names)]
fn seg_seg_closest(pa: V3, ea: V3, a: f64, qc: V3, ec: V3, c: f64, cross_eps: f64) -> (V3, V3) {
    let w0 = sub(pa, qc);
    let cr = cross(ea, ec);
    let det = dot(cr, cr);
    let b = dot(ea, ec);
    let dd = dot(ea, w0);
    let ee = dot(ec, w0);
    let (mut s, t);
    if det > cross_eps * a * c {
        let e2w = cross(ec, w0);
        s = clip(dot(cr, e2w) / det, 0.0, 1.0);
        let t_unc = (b * s + ee) / c;
        if t_unc < 0.0 {
            t = 0.0;
            s = clip(-dd / a, 0.0, 1.0);
        } else if t_unc > 1.0 {
            t = 1.0;
            s = clip((b - dd) / a, 0.0, 1.0);
        } else {
            t = t_unc;
        }
    } else {
        let s0 = -dd / a;
        let s1 = (b - dd) / a;
        let slo = mx(0.0, mn(s0, s1));
        let shi = mn(1.0, mx(s0, s1));
        if slo <= shi {
            s = (slo + shi) / 2.0;
        } else {
            s = if s0 < 0.0 && s1 < 0.0 { 0.0 } else { 1.0 };
        }
        t = clip((b * s + ee) / c, 0.0, 1.0);
    }
    (add_scl(pa, ea, s), add_scl(qc, ec, t))
}

/// `triClosestWithNormal`: the point of triangle `v` (edges `e`, their
/// squared lengths `e2`, unit normal `nu`) closest to `x` at height `h`.
fn tri_closest_with_normal(x: V3, v: &Tri, e: &Tri, e2: V3, nu: V3, h: f64) -> V3 {
    let xp = add_scl(x, nu, -h);
    let mut inside = true;
    let mut best_d2 = 0.0;
    let mut pt = [0.0; 3];
    for k in 0..3 {
        let en = cross(e[k], nu);
        let rel = sub(xp, v[k]);
        if dot(en, rel) > 0.0 {
            let s = clip(dot(e[k], rel) / e2[k], 0.0, 1.0);
            let cand = add_scl(v[k], e[k], s);
            let dif = sub(xp, cand);
            let d2 = dot(dif, dif);
            if inside || d2 < best_d2 {
                best_d2 = d2;
                pt = cand;
                inside = false;
            }
        }
    }
    if inside {
        xp
    } else {
        pt
    }
}

/// One triangle of a pair as `triTriClosestPair` takes it.
struct TriData<'a> {
    v: &'a Tri,
    e: &'a Tri,
    e2: V3,
    /// The other triangle's vertices' heights over this one, unnormalized.
    h: V3,
    n2: f64,
    nu: V3,
    inv_n: f64,
}

/// `triTriClosestPair`: the closest points of two triangles from the six
/// vertex : triangle and nine interior edge : edge tests; none when no
/// candidate is nearer than the bound.
fn tri_tri_closest_pair(
    t1: &TriData,
    t2: &TriData,
    use_bound: bool,
    max_d2: f64,
    cross_eps: f64,
) -> Option<(V3, V3, f64)> {
    let (p, q) = (t1.v, t2.v);
    let mut best_d2 = max_d2;
    let mut have_cand = false;
    let (mut p1, mut p2) = ([0.0; 3], [0.0; 3]);
    for j in 0..3 {
        if (use_bound || have_cand) && t1.h[j] * t1.h[j] >= best_d2 * t1.n2 {
            continue;
        }
        let pt = tri_closest_with_normal(q[j], p, t1.e, t1.e2, t1.nu, t1.h[j] * t1.inv_n);
        let dif = sub(q[j], pt);
        let d2 = dot(dif, dif);
        if (!use_bound && !have_cand) || d2 < best_d2 {
            best_d2 = d2;
            p1 = pt;
            p2 = q[j];
            have_cand = true;
        }
    }
    for i in 0..3 {
        if (use_bound || have_cand) && t2.h[i] * t2.h[i] >= best_d2 * t2.n2 {
            continue;
        }
        let qt = tri_closest_with_normal(p[i], q, t2.e, t2.e2, t2.nu, t2.h[i] * t2.inv_n);
        let dif = sub(qt, p[i]);
        let d2 = dot(dif, dif);
        if (!use_bound && !have_cand) || d2 < best_d2 {
            best_d2 = d2;
            p1 = p[i];
            p2 = qt;
            have_cand = true;
        }
    }
    for i in 0..3 {
        let a = t1.e2[i];
        for j in 0..3 {
            let c = t2.e2[j];
            let cr = cross(t1.e[i], t2.e[j]);
            let det = dot(cr, cr);
            if det <= cross_eps * a * c {
                continue;
            }
            let w0 = sub(p[i], q[j]);
            let e2w = cross(t2.e[j], w0);
            let snum = dot(cr, e2w);
            if snum > 0.0 && snum < det {
                let s = snum / det;
                let b = dot(t1.e[i], t2.e[j]);
                let ee = dot(t2.e[j], w0);
                let t = (b * s + ee) / c;
                if t > 0.0 && t < 1.0 {
                    let pt = add_scl(p[i], t1.e[i], s);
                    let qt = add_scl(q[j], t2.e[j], t);
                    let dif = sub(qt, pt);
                    let d2 = dot(dif, dif);
                    if (!use_bound && !have_cand) || d2 < best_d2 {
                        best_d2 = d2;
                        p1 = pt;
                        p2 = qt;
                        have_cand = true;
                    }
                }
            }
        }
    }
    if have_cand {
        Some((p1, p2, best_d2))
    } else {
        None
    }
}

/// `triLess`: (triangle, radius) pairs in lexicographic order.
fn tri_less(a: &Tri, r1: f64, b: &Tri, r2: f64) -> bool {
    for i in 0..3 {
        for j in 0..3 {
            if a[i][j] != b[i][j] {
                return a[i][j] < b[i][j];
            }
        }
    }
    r1 < r2
}

/// The face normal from the two edges other than the longest, and the
/// longest edge's squared length.
fn tri_normal(e: &Tri, e2: V3) -> (V3, f64) {
    if e2[0] >= e2[1] && e2[0] >= e2[2] {
        (cross(e[1], e[2]), e2[0])
    } else if e2[1] >= e2[2] {
        (cross(e[2], e[0]), e2[1])
    } else {
        (cross(e[0], e[1]), e2[2])
    }
}

/// `triangleTriangle`: two triangles of radii `r1` and `r2`; at most one
/// contact, or `Err` for a degenerate triangle, which the convex collider
/// takes instead.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
pub(super) fn triangle_triangle(
    margin: f64,
    ta: &Tri,
    r1: f64,
    tb: &Tri,
    r2: f64,
) -> Result<Option<Pre>, ()> {
    let (mut margin, mut r1, mut r2) = (margin, r1, r2);
    if !(r1 >= 0.0 && r2 >= 0.0) || !r1.is_finite() || !r2.is_finite() || !margin.is_finite() {
        return Err(());
    }
    // One order for the pair, whichever way round it is given.
    let (mut ta, mut tb) = (ta, tb);
    let mut swapped = false;
    if tri_less(tb, r2, ta, r1) {
        std::mem::swap(&mut ta, &mut tb);
        std::mem::swap(&mut r1, &mut r2);
        swapped = true;
    }
    let touch_rel = 1e-12;
    let pareps = 1e-16;
    let cross_eps = 1e-26;
    let sep_slack_rel = 0.0;
    let edgebias = 1e-6;
    let mut rsum = r1 + r2;
    let mut pad = rsum + margin;

    // Relative to the first triangle's first vertex.
    let a0 = ta[0];
    let mut p: Tri = [[0.0; 3], sub(ta[1], a0), sub(ta[2], a0)];
    let mut q: Tri = [sub(tb[0], a0), sub(tb[1], a0), sub(tb[2], a0)];
    let mut scale = if pad > 0.0 { pad } else { 0.0 };
    for pi in p.iter().skip(1) {
        for x in pi {
            let v = x.abs();
            if v.is_nan() {
                return Err(());
            }
            scale = mx(scale, v);
        }
    }
    for qi in &q {
        for x in qi {
            let v = x.abs();
            if v.is_nan() {
                return Err(());
            }
            scale = mx(scale, v);
        }
    }
    if !(scale > 0.0) || !scale.is_finite() {
        return Err(());
    }
    // Far from unit size: an exact power of two brings it back.
    let mut s_back = 1.0;
    if scale > 1e4 || scale < 1e-4 {
        // `frexp`'s exponent.
        let bits = scale.to_bits();
        let raw = ((bits >> 52) & 0x7ff) as i32;
        let mut exp = if raw == 0 {
            let b2 = (scale * 2f64.powi(64)).to_bits();
            ((b2 >> 52) & 0x7ff) as i32 - 1022 - 64
        } else {
            raw - 1022
        };
        exp = exp.clamp(-900, 900);
        let inv_s = 2f64.powi(-exp);
        s_back = 2f64.powi(exp);
        for pi in p.iter_mut().skip(1) {
            *pi = scl(*pi, inv_s);
        }
        for qi in &mut q {
            *qi = scl(*qi, inv_s);
        }
        r1 *= inv_s;
        r2 *= inv_s;
        margin *= inv_s;
        rsum = r1 + r2;
        pad = rsum + margin;
        scale *= inv_s;
    }
    let pad2 = if pad > 0.0 { pad * pad } else { 0.0 };
    let emit = |dist: f64, nrm: V3, p1: V3, p2: V3| -> Result<Option<Pre>, ()> {
        let mut pos = [0.0; 3];
        for k in 0..3 {
            pos[k] = a0[k] + s_back * (p1[k] + p2[k] + (r1 - r2) * nrm[k]) / 2.0;
        }
        let normal = if swapped { scl(nrm, -1.0) } else { nrm };
        Ok(Some(pre(dist * s_back, pos, normal)))
    };

    // 0. The centroid difference as a separating axis.
    let cd = [
        q[0][0] + q[1][0] + q[2][0] - p[1][0] - p[2][0],
        q[0][1] + q[1][1] + q[2][1] - p[1][1] - p[2][1],
        q[0][2] + q[1][2] + q[2][2] - p[1][2] - p[2][2],
    ];
    let cd2 = dot(cd, cd);
    if cd2 > 0.0 {
        let (cp1, cp2) = (dot(p[1], cd), dot(p[2], cd));
        let (cq0, cq1, cq2) = (dot(q[0], cd), dot(q[1], cd), dot(q[2], cd));
        let p1_max = mx(0.0, mx(cp1, cp2));
        let p2_min = mn(cq0, mn(cq1, cq2));
        let g_cd = p2_min - p1_max;
        if g_cd > 0.0 && g_cd * g_cd >= pad2 * cd2 {
            return Ok(None);
        }
    }

    // Edges, and the face normals.
    let (mut e1, mut e2): (Tri, Tri) = ([[0.0; 3]; 3], [[0.0; 3]; 3]);
    let (mut e1_2, mut e2_2) = ([0.0; 3], [0.0; 3]);
    for i in 0..3 {
        let i1 = (i + 1) % 3;
        e1[i] = sub(p[i1], p[i]);
        e2[i] = sub(q[i1], q[i]);
        e1_2[i] = dot(e1[i], e1[i]);
        e2_2[i] = dot(e2[i], e2[i]);
    }
    let (n1, l1_max2) = tri_normal(&e1, e1_2);
    let n1_2 = dot(n1, n1);
    if !(n1_2 > pareps * l1_max2 * l1_max2) {
        return Err(());
    }
    let (n2, l2_max2) = tri_normal(&e2, e2_2);
    let n2_2 = dot(n2, n2);
    if !(n2_2 > pareps * l2_max2 * l2_max2) {
        return Err(());
    }

    // 1a. The planes of the first triangle.
    let d_n1 = [dot(q[0], n1), dot(q[1], n1), dot(q[2], n1)];
    let d1_min = mn(d_n1[0], mn(d_n1[1], d_n1[2]));
    let d1_max = mx(d_n1[0], mx(d_n1[1], d_n1[2]));
    if d1_min > 0.0 && d1_min * d1_min >= pad2 * n1_2 {
        return Ok(None);
    }
    if d1_max < 0.0 && d1_max * d1_max >= pad2 * n1_2 {
        return Ok(None);
    }
    // 1b. And of the second.
    let c2_raw = dot(q[0], n2);
    let g_n2 = [-c2_raw, dot(p[1], n2) - c2_raw, dot(p[2], n2) - c2_raw];
    let g2_min = mn(g_n2[0], mn(g_n2[1], g_n2[2]));
    let g2_max = mx(g_n2[0], mx(g_n2[1], g_n2[2]));
    if g2_max < 0.0 && g2_max * g2_max >= pad2 * n2_2 {
        return Ok(None);
    }
    if g2_min > 0.0 && g2_min * g2_min >= pad2 * n2_2 {
        return Ok(None);
    }

    let touch = touch_rel * scale;
    let touch2 = touch * touch;
    let inv_n1 = 1.0 / n1_2.sqrt();
    let inv_n2 = 1.0 / n2_2.sqrt();
    let n1u = scl(n1, inv_n1);
    let n2u = scl(n2, inv_n2);

    let mut best_gap = d1_min * inv_n1;
    let mut best_nrm = n1u;
    let mut best_kind = 0;
    let (mut best_p1, mut best_p2) = ([0.0; 3], [0.0; 3]);
    let gap_n1neg = -d1_max * inv_n1;
    if gap_n1neg > best_gap {
        best_gap = gap_n1neg;
        best_nrm = scl(n1u, -1.0);
    }
    let gap_n2pos = -g2_max * inv_n2;
    if gap_n2pos > best_gap {
        best_gap = gap_n2pos;
        best_nrm = n2u;
        best_kind = 1;
    }
    let gap_n2neg = g2_min * inv_n2;
    if gap_n2neg > best_gap {
        best_gap = gap_n2neg;
        best_nrm = scl(n2u, -1.0);
        best_kind = 1;
    }
    if best_gap >= pad {
        return Ok(None);
    }

    let best_face_gap = best_gap;
    let mut ee_gap = best_face_gap - touch;
    let mut ee_nrm = [0.0; 3];
    let (mut ee_p1, mut ee_p2) = ([0.0; 3], [0.0; 3]);
    let mut have_ee = false;
    let mut separated = best_gap > touch;
    let mut sep_gap = best_gap;
    let mut sep_nrm = best_nrm;

    // 1b.5. Separated along a face normal with the supporting feature
    // over the reference triangle: that is the distance.
    if separated {
        let (ov, wit) = if best_kind == 0 {
            face_support_witness(best_nrm, false, &q, &p, &e1, n1u, touch, pareps, scale)
        } else {
            face_support_witness(best_nrm, true, &p, &q, &e2, n2u, touch, pareps, scale)
        };
        if ov > 0 {
            let (p1, p2, h);
            if best_kind == 0 {
                p2 = wit;
                h = dot(p2, best_nrm);
                p1 = add_scl(p2, best_nrm, -h);
            } else {
                p1 = wit;
                h = dot(q[0], best_nrm) - dot(p1, best_nrm);
                p2 = add_scl(p1, best_nrm, h);
            }
            let dist = h - rsum;
            if dist >= margin {
                return Ok(None);
            }
            return emit(dist, best_nrm, p1, p2);
        }
    }

    // 1c. The six in-plane edge normals.
    if !separated {
        let mut k = 0;
        while k < 3 && !separated {
            let en = cross(e1[k], n1u);
            let pmax = dot(en, p[k]);
            let qmin = mn(dot(en, q[0]), mn(dot(en, q[1]), dot(en, q[2])));
            let g_raw = qmin - pmax;
            if g_raw > 0.0 {
                if g_raw * g_raw >= pad2 * e1_2[k] {
                    return Ok(None);
                }
                if g_raw * g_raw > touch2 * e1_2[k] {
                    let inv = 1.0 / e1_2[k].sqrt();
                    separated = true;
                    sep_gap = g_raw * inv;
                    sep_nrm = scl(en, inv);
                }
            }
            k += 1;
        }
        let mut k = 0;
        while k < 3 && !separated {
            let en = cross(e2[k], n2u);
            let qmax = dot(en, q[k]);
            let pmin = mn(dot(en, p[0]), mn(dot(en, p[1]), dot(en, p[2])));
            let g_raw = pmin - qmax;
            if g_raw > 0.0 {
                if g_raw * g_raw >= pad2 * e2_2[k] {
                    return Ok(None);
                }
                if g_raw * g_raw > touch2 * e2_2[k] {
                    let inv = 1.0 / e2_2[k].sqrt();
                    separated = true;
                    sep_gap = g_raw * inv;
                    sep_nrm = scl(en, -inv);
                }
            }
            k += 1;
        }
    }

    // 1d. The nine edge-cross axes.
    let face_bias = best_face_gap + edgebias * mx(-best_face_gap, 0.0) + touch;
    for i in 0..3 {
        let i1 = (i + 1) % 3;
        let iopp = (i + 2) % 3;
        for j in 0..3 {
            let j1 = (j + 1) % 3;
            let jopp = (j + 2) % 3;
            let ax = cross(e1[i], e2[j]);
            let ax2 = dot(ax, ax);
            if ax2 <= cross_eps * e1_2[i] * e2_2[j] {
                // Nearly parallel edges: their perpendicular offset, for
                // separation only.
                if !separated && e1_2[i] > 0.0 {
                    let diff = sub(q[j], p[i]);
                    let off = add_scl(diff, e1[i], -dot(diff, e1[i]) / e1_2[i]);
                    let off2 = dot(off, off);
                    if off2 > touch2 {
                        let (a1_0, a1_1, a1_o) =
                            (dot(off, p[i]), dot(off, p[i1]), dot(off, p[iopp]));
                        let (a2_0, a2_1, a2_o) =
                            (dot(off, q[j]), dot(off, q[j1]), dot(off, q[jopp]));
                        let p1_min = mn(a1_o, mn(a1_0, a1_1));
                        let p1_max = mx(a1_o, mx(a1_0, a1_1));
                        let p2_min = mn(a2_o, mn(a2_0, a2_1));
                        let p2_max = mx(a2_o, mx(a2_0, a2_1));
                        let gpos = p2_min - p1_max;
                        let gneg = p1_min - p2_max;
                        let g_raw = mx(gpos, gneg);
                        if g_raw > 0.0 {
                            if g_raw * g_raw >= pad2 * off2 {
                                return Ok(None);
                            }
                            if g_raw * g_raw > touch2 * off2 {
                                let inv_o = 1.0 / off2.sqrt();
                                separated = true;
                                sep_gap = g_raw * inv_o;
                                sep_nrm = scl(off, if gpos >= gneg { inv_o } else { -inv_o });
                            }
                        }
                    }
                }
                continue;
            }
            let (a0_p, a1_p, ao_p) = (dot(ax, p[i]), dot(ax, p[i1]), dot(ax, p[iopp]));
            let (b0_p, b1_p, bo_p) = (dot(ax, q[j]), dot(ax, q[j1]), dot(ax, q[jopp]));
            let (ae_min, ae_max) = (mn(a0_p, a1_p), mx(a0_p, a1_p));
            let (be_min, be_max) = (mn(b0_p, b1_p), mx(b0_p, b1_p));
            let (p1_min, p1_max) = (mn(ao_p, ae_min), mx(ao_p, ae_max));
            let (p2_min, p2_max) = (mn(bo_p, be_min), mx(bo_p, be_max));
            let gpos_raw = p2_min - p1_max;
            let gneg_raw = p1_min - p2_max;
            let gmax_raw = mx(gpos_raw, gneg_raw);
            if gmax_raw > 0.0 {
                if gmax_raw * gmax_raw >= pad2 * ax2 {
                    return Ok(None);
                }
                if gmax_raw * gmax_raw > touch2 * ax2
                    && (!separated || gmax_raw * gmax_raw > sep_gap * sep_gap * ax2)
                {
                    let inv_ax = 1.0 / ax2.sqrt();
                    separated = true;
                    sep_gap = gmax_raw * inv_ax;
                    sep_nrm = scl(
                        ax,
                        if gpos_raw >= gneg_raw {
                            inv_ax
                        } else {
                            -inv_ax
                        },
                    );
                }
            }
            if separated {
                continue;
            }
            // A candidate for the touching regime.
            let mut thresh = if best_kind != 2 { face_bias } else { best_gap };
            let gate = mn(thresh, ee_gap);
            if gate > 0.0 {
                if gmax_raw <= 0.0 || gmax_raw * gmax_raw <= gate * gate * ax2 {
                    continue;
                }
            } else if gmax_raw < 0.0 && gmax_raw * gmax_raw >= gate * gate * ax2 {
                continue;
            }
            let inv = 1.0 / ax2.sqrt();
            let gpos = gpos_raw * inv;
            let gneg = gneg_raw * inv;
            if gpos >= pad || gneg >= pad {
                return Ok(None);
            }
            let ext1_pos = (ae_min - ao_p) * inv;
            let ext2_pos = (bo_p - be_max) * inv;
            let cand_pos_ee = ext1_pos >= -touch && ext2_pos >= -touch && gpos > ee_gap;
            let cand_pos_best = ext1_pos > touch && ext2_pos > touch && gpos > thresh;
            let ext1_neg = (ao_p - ae_max) * inv;
            let ext2_neg = (be_min - bo_p) * inv;
            let cand_neg_ee = ext1_neg >= -touch && ext2_neg >= -touch && gneg > ee_gap;
            let cand_neg_best = ext1_neg > touch && ext2_neg > touch && gneg > thresh;
            if cand_pos_ee || cand_pos_best || cand_neg_ee || cand_neg_best {
                let (ep1, ep2) =
                    seg_seg_closest(p[i], e1[i], e1_2[i], q[j], e2[j], e2_2[j], cross_eps);
                let n_u = scl(ax, inv);
                let ed = sub(ep2, ep1);
                let et = add_scl(ed, n_u, -dot(ed, n_u));
                if dot(et, et) <= 16.0 * touch2 {
                    if cand_pos_ee {
                        ee_gap = gpos;
                        ee_nrm = n_u;
                        ee_p1 = ep1;
                        ee_p2 = ep2;
                        have_ee = true;
                    }
                    if cand_pos_best {
                        best_gap = gpos;
                        best_nrm = n_u;
                        best_p1 = ep1;
                        best_p2 = ep2;
                        best_kind = 2;
                        thresh = best_gap;
                    }
                    if cand_neg_ee && gneg > ee_gap {
                        ee_gap = gneg;
                        ee_nrm = scl(n_u, -1.0);
                        ee_p1 = ep1;
                        ee_p2 = ep2;
                        have_ee = true;
                    }
                    if cand_neg_best && gneg > thresh {
                        best_gap = gneg;
                        best_nrm = scl(n_u, -1.0);
                        best_p1 = ep1;
                        best_p2 = ep2;
                        best_kind = 2;
                    }
                }
            }
        }
    }

    let td1 = TriData {
        v: &p,
        e: &e1,
        e2: e1_2,
        h: d_n1,
        n2: n1_2,
        nu: n1u,
        inv_n: inv_n1,
    };
    let td2 = TriData {
        v: &q,
        e: &e2,
        e2: e2_2,
        h: g_n2,
        n2: n2_2,
        nu: n2u,
        inv_n: inv_n2,
    };

    // 2. Separated cores: the exact closest pair.
    if separated {
        let Some((p1, p2, best_d2)) = tri_tri_closest_pair(&td1, &td2, true, pad2, cross_eps)
        else {
            return Ok(None);
        };
        let dst = best_d2.sqrt();
        let dist = dst - rsum;
        if dist >= margin {
            return Ok(None);
        }
        let nrm = if dst > touch
            && !(dst <= 10.0 * touch && dst - sep_gap <= 1e-2 * dst + sep_slack_rel * touch)
        {
            let inv = 1.0 / dst;
            [
                (p2[0] - p1[0]) * inv,
                (p2[1] - p1[1]) * inv,
                (p2[2] - p1[2]) * inv,
            ]
        } else {
            sep_nrm
        };
        return emit(dist, nrm, p1, p2);
    }

    // 3. Intersecting or touching cores, along the winning axis.
    let mut dist = best_gap - rsum;
    if dist >= margin {
        return Ok(None);
    }
    let mut nrm = best_nrm;
    let (p1, p2);
    if best_kind == 0 || best_kind == 1 {
        let (ov, wit) = if best_kind == 0 {
            face_support_witness(nrm, false, &q, &p, &e1, n1u, touch, pareps, scale)
        } else {
            face_support_witness(nrm, true, &p, &q, &e2, n2u, touch, pareps, scale)
        };
        if ov < 0 {
            return Err(());
        }
        if ov > 0 {
            if best_kind == 0 {
                p2 = wit;
                let h = dot(p2, nrm);
                p1 = add_scl(p2, nrm, -h);
            } else {
                p1 = wit;
                let h = dot(q[0], nrm) - dot(p1, nrm);
                p2 = add_scl(p1, nrm, h);
            }
        } else if have_ee {
            // No overlapping support under the biased face: the edge axis.
            best_gap = ee_gap;
            dist = best_gap - rsum;
            if dist >= margin {
                return Ok(None);
            }
            nrm = ee_nrm;
            p1 = ee_p1;
            p2 = ee_p2;
        } else {
            // Grazing: the closest pair, either way round. (No candidate
            // leaves the witnesses as MuJoCo's uninitialized ones are not
            // defined; the origin stands in.)
            let (a, b, _) = tri_tri_closest_pair(&td1, &td2, false, 0.0, cross_eps)
                .unwrap_or(([0.0; 3], [0.0; 3], 0.0));
            p1 = a;
            p2 = b;
        }
    } else {
        p1 = best_p1;
        p2 = best_p2;
    }
    emit(dist, nrm, p1, p2)
}

/// One precontact of a geom : element or element : element pair, as the
/// narrowphase keeps them before the contacts are made.
pub(super) struct ElemPre {
    pub e0: usize,
    pub e1: Option<usize>,
    pub sub_g: i64,
    /// The caller's own index of the item.
    pub tag: usize,
    pub pre: Pre,
}

const FEAT_VERT: u8 = 0;
const FEAT_BOXROD: u8 = 1;
const FEAT_EDGE: u8 = 2;
const FEAT_FACE: u8 = 3;
const FEAT_INTERIOR: u8 = 4;

/// A witness point's topological feature on its element (`mjFlexFeat`):
/// the vertices that carry it, sorted, and all the element's, sorted.
#[derive(Clone, Copy)]
struct Feat {
    kind: u8,
    v: [i64; 4],
    sv: [i64; 4],
    len: f64,
}

/// `sortVerts4`.
fn sort_verts4(v: &mut [i64; 4], n: usize) {
    v[..n].sort_unstable();
    for x in v.iter_mut().skip(n) {
        *x = -1;
    }
}

/// `classifyFlexFeature`; `half` is the larger half-size of the section
/// of a rod whose element is a box.
fn classify(f: &Flex, x: &[V3], e: usize, half: Option<f64>, q: V3, eps: f64) -> Feat {
    let dim = f.dim;
    let ev = &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)];
    let pts: Vec<V3> = ev.iter().map(|&v| x[v]).collect();
    let w = super::collision::simplex_weights(q, &pts);
    let mut out = Feat {
        kind: FEAT_INTERIOR,
        v: [-1; 4],
        sv: [-1; 4],
        len: 0.0,
    };
    let mut cnt = 0;
    for k in 0..ev.len() {
        out.sv[k] = ev[k] as i64;
        if w[k] > eps {
            out.v[cnt] = ev[k] as i64;
            cnt += 1;
        }
    }
    sort_verts4(&mut out.sv, ev.len());
    sort_verts4(&mut out.v, cnt);
    let dist3 = |a: i64, b: i64| norm(sub(x[a as usize], x[b as usize]));
    if let (1, Some(half)) = (cnt, half) {
        out.kind = FEAT_BOXROD;
        out.len = mx(dist3(out.sv[0], out.sv[1]), 2.0 * half);
    } else if cnt == 1 {
        out.kind = FEAT_VERT;
        out.len = 0.0;
    } else if cnt == 2 && dim >= 2 {
        out.kind = FEAT_EDGE;
        out.len = dist3(out.v[0], out.v[1]);
    } else if cnt == 3 && dim == 3 {
        out.kind = FEAT_FACE;
        let d01 = dist3(out.v[0], out.v[1]);
        let d12 = dist3(out.v[1], out.v[2]);
        let d20 = dist3(out.v[2], out.v[0]);
        out.len = mx(d01, mx(d12, d20));
    } else {
        out.kind = FEAT_INTERIOR;
        out.v = out.sv;
        out.len = 0.0;
    }
    out
}

/// `cmpInt4` and `flexFeatCompare`.
fn cmp4(a: &[i64; 4], b: &[i64; 4]) -> i32 {
    for k in 0..4 {
        if a[k] != b[k] {
            return if a[k] < b[k] { -1 } else { 1 };
        }
    }
    0
}
fn feat_cmp(a: &Feat, b: &Feat) -> i32 {
    if a.kind != b.kind {
        return if a.kind < b.kind { -1 } else { 1 };
    }
    cmp4(&a.v, &b.v)
}

/// `flexFeatPosMatch`: the witnesses agree within a tolerance scaled by
/// the feature (vertices and interiors always do).
fn feat_pos_match(a: &Feat, qa: V3, b: &Feat, qb: V3, eps: f64) -> bool {
    if a.kind == FEAT_VERT || a.kind == FEAT_INTERIOR {
        return true;
    }
    let tol = mx(eps * mx(a.len, b.len), 1e-9);
    let (dx, dy, dz) = (qa[0] - qb[0], qa[1] - qb[1], qa[2] - qb[2]);
    dx * dx + dy * dy + dz * dz <= tol * tol
}

/// `dedupFlexPreContacts` for one run of pairs — one geom `g` against
/// flex `fl0`'s elements, or the elements of `fl0` against those of
/// `fl1` — in the pairs' order: of the precontacts that adjacent
/// elements emit for the same shared feature with aligned normals and
/// matching witnesses, only the dominant one (the deepest, then the first)
/// is kept.
pub(super) fn dedup(
    m: &Model,
    d: &Data,
    g: Option<usize>,
    fl0: usize,
    fl1: Option<usize>,
    items: &mut Vec<ElemPre>,
) {
    // At least two emitting pairs.
    let mut npair = 0;
    for i in 0..items.len() {
        if i == 0
            || items[i].e0 != items[i - 1].e0
            || items[i].e1 != items[i - 1].e1
            || items[i].sub_g != items[i - 1].sub_g
        {
            npair += 1;
        }
    }
    if npair <= 1 {
        return;
    }
    let is_ee = fl1.is_some();
    let (f0, f1) = (&m.flexes[fl0], fl1.map(|f| &m.flexes[f]));
    let analytic = if let Some(f1) = f1 {
        (f0.dim == 1 || f1.dim == 1) || (f0.dim == 2 && f1.dim == 2)
    } else {
        f0.dim <= 2
            && matches!(
                m.geoms[g.unwrap()].ty,
                GeomType::Sphere | GeomType::Capsule | GeomType::Box
            )
    };
    // GJK witnesses on curved surfaces converge as sqrt(ccd_tolerance).
    let eps = if analytic {
        1e-10
    } else {
        mn(1e-2, 2.0 * m.opt.ccd_tolerance.sqrt())
    };
    // A box-section rod's elements are boxes, of no radius.
    let section = |fi: usize, e: usize| {
        let s = super::rod::box_size(&m.flexes[fi]).filter(|_| analytic)?;
        super::rod::box_elem(m, d, fi, e).map(|_| s[0])
    };
    let (x0, x1) = (&d.flexvert_xpos[fl0], fl1.map(|f| &d.flexvert_xpos[f]));

    struct Entry {
        slot: usize,
        e0: usize,
        e1: Option<usize>,
        sub_g: i64,
        dist: f64,
        pos: V3,
        cmp_n: V3,
        q0: V3,
        q1: V3,
        f0: Feat,
        f1: Feat,
    }
    let none = Feat {
        kind: FEAT_INTERIOR,
        v: [-1; 4],
        sv: [-1; 4],
        len: 0.0,
    };
    let mut entries: Vec<Entry> = Vec::new();
    for (slot, it) in items.iter().enumerate() {
        let half0 = section(fl0, it.e0);
        let half1 = fl1.and_then(|f| section(f, it.e1.unwrap()));
        let r0 = if half0.is_some() { 0.0 } else { f0.radius };
        let r1 = if half1.is_some() {
            0.0
        } else {
            f1.map_or(0.0, |f| f.radius)
        };
        let mut cur = Entry {
            slot,
            e0: it.e0,
            e1: it.e1,
            sub_g: it.sub_g,
            dist: it.pre.dist,
            pos: it.pre.pos,
            cmp_n: it.pre.normal,
            q0: [0.0; 3],
            q1: [0.0; 3],
            f0: none,
            f1: none,
        };
        if !is_ee {
            cur.q0 = add_scl(cur.pos, cur.cmp_n, r0 + 0.5 * cur.dist);
            cur.f0 = classify(f0, x0, cur.e0, half0, cur.q0, eps);
            if cur.f0.kind == FEAT_INTERIOR {
                continue;
            }
        } else {
            cur.q0 = add_scl(cur.pos, cur.cmp_n, -(r0 + 0.5 * cur.dist));
            cur.q1 = add_scl(cur.pos, cur.cmp_n, r1 + 0.5 * cur.dist);
            cur.f0 = classify(f0, x0, cur.e0, half0, cur.q0, eps);
            cur.f1 = classify(
                f1.unwrap(),
                x1.unwrap(),
                cur.e1.unwrap(),
                half1,
                cur.q1,
                eps,
            );
            if cur.f0.kind == FEAT_INTERIOR && cur.f1.kind == FEAT_INTERIOR {
                continue;
            }
            // A self-collision's features in one order, so (e1, e2)
            // matches (e2, e1).
            if Some(fl0) == fl1 && feat_cmp(&cur.f1, &cur.f0) < 0 {
                std::mem::swap(&mut cur.f0, &mut cur.f1);
                std::mem::swap(&mut cur.q0, &mut cur.q1);
                cur.cmp_n = scl(cur.cmp_n, -1.0);
            }
        }
        entries.push(cur);
    }

    // A sphere's or capsule's normal is arbitrary when its centreline lies
    // in the element.
    let sphere_cap = !is_ee
        && analytic
        && super::rod::box_size(f0).is_none()
        && matches!(m.geoms[g.unwrap()].ty, GeomType::Sphere | GeomType::Capsule);
    let degen_dist = if sphere_cap {
        1e-9 - m.geoms[g.unwrap()].size[0] - f0.radius
    } else {
        0.0
    };

    let mut keep = vec![true; items.len()];
    for (i, a) in entries.iter().enumerate() {
        let pure_vert = a.f0.kind == FEAT_VERT && (!is_ee || a.f1.kind == FEAT_VERT);
        let min_cos = if pure_vert && !analytic { 0.9 } else { 0.99 };
        for (bi, ent) in entries.iter().enumerate() {
            if bi == i {
                continue;
            }
            if !is_ee {
                if ent.e0 == a.e0 && ent.sub_g == a.sub_g {
                    continue;
                }
            } else if (ent.e0 == a.e0 && ent.e1 == a.e1)
                || (Some(fl0) == fl1 && Some(ent.e0) == a.e1 && ent.e1 == Some(a.e0))
            {
                continue;
            }
            if ent.dist > a.dist {
                continue;
            }
            if feat_cmp(&ent.f0, &a.f0) != 0 || (is_ee && feat_cmp(&ent.f1, &a.f1) != 0) {
                continue;
            }
            if !(sphere_cap && ent.dist <= degen_dist && a.dist <= degen_dist)
                && dot(ent.cmp_n, a.cmp_n) <= min_cos
            {
                continue;
            }
            if !feat_pos_match(&ent.f0, ent.q0, &a.f0, a.q0, eps)
                || (is_ee && !feat_pos_match(&ent.f1, ent.q1, &a.f1, a.q1, eps))
            {
                continue;
            }
            let mut cmp = if ent.dist < a.dist {
                -1
            } else {
                cmp4(&ent.f0.sv, &a.f0.sv)
            };
            if cmp == 0 && is_ee {
                cmp = cmp4(&ent.f1.sv, &a.f1.sv);
            }
            for k in 0..3 {
                if cmp == 0 && ent.pos[k] != a.pos[k] {
                    cmp = if ent.pos[k] < a.pos[k] { -1 } else { 1 };
                }
            }
            for k in 0..3 {
                if cmp == 0 && ent.cmp_n[k] != a.cmp_n[k] {
                    cmp = if ent.cmp_n[k] < a.cmp_n[k] { -1 } else { 1 };
                }
            }
            if cmp < 0 || (cmp == 0 && ent.slot < a.slot) {
                keep[a.slot] = false;
                break;
            }
        }
    }
    let mut k = 0;
    items.retain(|_| {
        k += 1;
        keep[k - 1]
    });
}
