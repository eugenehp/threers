//! Height fields against convex shapes, after MuJoCo's
//! `engine_collision_nonconvex.c`: a field is collided one cell triangle
//! at a time, each a prism down to the field's base. A prism's cut walls
//! and seams with its neighbours are not surface, so a contact the convex
//! collider finds on one is moved onto a real exterior face or rejected,
//! and contacts neighbouring prisms share are merged.

use super::gjk::Obj;
use super::math::*;
use super::model::GeomType;

/// Cosine tolerance on unit normals: <= tol is perpendicular, >= 1 - tol
/// parallel.
const ANG_TOL: f64 = 1e-5;
/// Distance tolerance for point-in-face and plane-crossing tests.
const DIST_TOL: f64 = 1e-5;
/// The most a fallback's projected depth may exceed EPA's.
const DEPTH_RATIO_MAX: f64 = 7.0;
/// Sideways tilt when probing a wide object straddling a prism face.
const PROBE_TILT: f64 = 0.25;

/// A contact feature of a prism against EPA's normal.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum ConClass {
    /// On a real exterior feature: keep.
    Valid = 0,
    /// On an internal wall: project onto an exterior face.
    Project = 1,
    /// Leaning across a coplanar seam: the neighbour owns it.
    Seam = 2,
}

/// The vertices of each prism face as bits: top (3, 4, 5), bottom
/// (0, 1, 2) and the three side walls.
const HFIELD_FACE_MASK: [i32; 5] = [0x38, 0x07, 0x1b, 0x36, 0x2d];

/// A one-bit face mask's face index.
fn hfield_face_index(mask: i32) -> usize {
    ((mask > 1) as usize) + ((mask > 2) as usize) + ((mask > 4) as usize) + ((mask > 8) as usize)
}

/// What of a prism is exterior, in the field's frame.
struct HFieldPrism {
    /// The top triangle's outward unit normal.
    tri_n: V3,
    /// Which triangle of its cell (0 or 1).
    tri: usize,
    /// Bit `f` set when face `f` is exterior.
    facemask: i32,
}

/// A face's vertices, counter-clockwise from outside.
fn hfield_face_verts(face: usize) -> &'static [usize] {
    const VERTS: [&[usize]; 5] = [
        &[3, 4, 5],
        &[0, 2, 1],
        &[3, 0, 1, 4],
        &[4, 1, 2, 5],
        &[5, 2, 0, 3],
    ];
    VERTS[face]
}

/// An exterior face's outward unit normal in the field's frame; the
/// diagonal cut walls are never exterior and give zero.
fn hfield_face_normal(hf: &HFieldPrism, face: usize) -> V3 {
    const N: [[V3; 5]; 2] = [
        [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
    ];
    if face == 0 {
        hf.tri_n
    } else {
        N[hf.tri][face]
    }
}

fn tri_normal(v: &[V3; 3]) -> V3 {
    let mut res = cross(sub(v[1], v[0]), sub(v[2], v[0]));
    normalize(&mut res);
    res
}

/// `mjc_hfieldPrismId`.
pub fn hfield_prism_id(r: usize, c: usize, tri: usize, nc: usize) -> i32 {
    ((r * nc + c) * 2 + tri) as i32
}

/// `mjc_hfieldPrismCoords`: (row, column, triangle).
pub fn hfield_prism_coords(prism_id: i32, nc: usize) -> (i32, i32, usize) {
    let cell = prism_id / 2;
    (cell / nc as i32, cell % nc as i32, (prism_id % 2) as usize)
}

/// `mjc_hfieldCellMask`: which of a cell's two prisms have a top vertex at
/// or above `zmin`.
pub fn hfield_cell_mask(
    hdata: &[f32],
    ncol: usize,
    size2: f64,
    r: usize,
    c: usize,
    zmin: f64,
) -> u8 {
    let h00 = hdata[r * ncol + c] as f64 * size2;
    let h10 = hdata[(r + 1) * ncol + c] as f64 * size2;
    let h01 = hdata[r * ncol + (c + 1)] as f64 * size2;
    let h11 = hdata[(r + 1) * ncol + (c + 1)] as f64 * size2;
    let mut mask = 0;
    if !(h10 < zmin && h00 < zmin && h11 < zmin) {
        mask |= 1;
    }
    if !(h00 < zmin && h01 < zmin && h11 < zmin) {
        mask |= 2;
    }
    mask
}

/// `mjc_hfieldTopTriangle`: a prism's top triangle in the field's frame,
/// counter-clockwise from above.
pub fn hfield_top_triangle(obj: &Obj, prism_id: i32) -> [V3; 3] {
    let (nrow, ncol) = (obj.hfield_nrow, obj.hfield_ncol);
    let hdata = obj.hfield_data.expect("height field without data");
    let (size_x, size_y, size_z) = (obj.size[0], obj.size[1], obj.size[2]);
    let (r, c, tri) = hfield_prism_coords(prism_id, ncol - 1);
    let (r, c) = (r as usize, c as usize);
    let dx = (2.0 * size_x) / (ncol - 1) as f64;
    let dy = (2.0 * size_y) / (nrow - 1) as f64;
    let gc = [c, c + tri, c + 1];
    let gr = [r + 1 - tri, r, r + 1];
    let mut res = [[0.0; 3]; 3];
    for k in 0..3 {
        res[k] = [
            dx * gc[k] as f64 - size_x,
            dy * gr[k] as f64 - size_y,
            hdata[gr[k] * ncol + gc[k]] as f64 * size_z,
        ];
    }
    res
}

/// `mjc_initHFieldPrism`: makes a field's collision object one of its
/// prisms, the bottom vertices under the top ones at the field's base.
pub fn init_hfield_prism(obj: &mut Obj, prism_id: i32) {
    let top = hfield_top_triangle(obj, prism_id);
    for k in 0..3 {
        obj.prism[3 + k] = top[k];
        obj.prism[k] = [top[k][0], top[k][1], -obj.size[3]];
    }
    obj.prism_id = prism_id;
}

/// The prism across top edge `k` (edges 3-4, 4-5, 5-3), or -1 on the
/// field's rim.
fn hfield_neighbor_prism_id(obj: &Obj, k: usize) -> i32 {
    let (nrow, ncol) = (obj.hfield_nrow as i32, obj.hfield_ncol as i32);
    let (r, c, tri) = hfield_prism_coords(obj.prism_id, obj.hfield_ncol - 1);
    const DR: [[i32; 3]; 2] = [[0, 0, 1], [-1, 0, 0]];
    const DC: [[i32; 3]; 2] = [[-1, 0, 0], [0, 1, 0]];
    let nr = r + DR[tri][k];
    let nc = c + DC[tri][k];
    if nr < 0 || nr >= nrow - 1 || nc < 0 || nc >= ncol - 1 {
        return -1;
    }
    hfield_prism_id(nr as usize, nc as usize, 1 - tri, (ncol - 1) as usize)
}

/// Classifies a normal leaning across the top edge above side wall `s`;
/// the flag says whether it leans outward across that edge at all.
fn hfield_seam_edge_cliff(obj: &Obj, hf: &HFieldPrism, s: usize, local_n: V3) -> (ConClass, bool) {
    let k = s - 2;
    const NEXT: [usize; 3] = [1, 2, 0];
    let edge = sub(obj.prism[3 + NEXT[k]], obj.prism[3 + k]);
    let mut m_out = cross(edge, hf.tri_n);
    if normalize(&mut m_out) < MINVAL {
        return (ConClass::Valid, true);
    }
    let leaned = dot(local_n, m_out) > ANG_TOL;
    if !leaned {
        return (ConClass::Valid, leaned);
    }
    // On the rim the wall below is a real face.
    if hf.facemask & (1 << s) != 0 {
        return (ConClass::Valid, leaned);
    }
    let nbr_id = hfield_neighbor_prism_id(obj, k);
    if nbr_id < 0 {
        return (ConClass::Valid, leaned);
    }
    let v = hfield_top_triangle(obj, nbr_id);
    let nbr_n = tri_normal(&v);
    if dot(nbr_n, m_out) > ANG_TOL {
        // A convex ridge: valid while the normal stays between the two
        // triangles' normals.
        let m_in_neighbor = cross(edge, nbr_n);
        let mlen = norm(m_in_neighbor);
        if mlen >= MINVAL && dot(local_n, m_in_neighbor) > ANG_TOL * mlen {
            return (ConClass::Project, leaned);
        }
        return (ConClass::Valid, leaned);
    }
    if dot(nbr_n, hf.tri_n) > 1.0 - ANG_TOL {
        return (ConClass::Seam, leaned);
    }
    (ConClass::Project, leaned)
}

/// Whether the normal leans across the interior bottom edge below side
/// wall `s` (the base is flat, so every such seam is coplanar), and
/// whether it leans outward across that edge at all.
fn hfield_bottom_edge_cliff(obj: &Obj, hf: &HFieldPrism, s: usize, local_n: V3) -> (bool, bool) {
    let k = s - 2;
    const NEXT: [usize; 3] = [1, 2, 0];
    let pa = obj.prism[k];
    let pb = obj.prism[NEXT[k]];
    let mx = pb[1] - pa[1];
    let my = pa[0] - pb[0];
    let mlen = (mx * mx + my * my).sqrt();
    let leaned = mlen >= MINVAL && mx * local_n[0] + my * local_n[1] > ANG_TOL * mlen;
    (leaned && hf.facemask & (1 << s) == 0, leaned)
}

/// Whether `pt` is within `tol` of the face's outline, seen along `n`.
fn hfield_point_in_face_prism(pt: V3, gv: &[V3], n: V3, tol: f64) -> bool {
    let nvert = gv.len();
    for i in 0..nvert {
        let inxt = if i + 1 == nvert { 0 } else { i + 1 };
        let edge = sub(gv[inxt], gv[i]);
        let m_out = cross(edge, n);
        let mlen = norm(m_out);
        if mlen < MINVAL {
            continue;
        }
        let rel = sub(pt, gv[i]);
        if dot(rel, m_out) > tol * mlen {
            return false;
        }
    }
    true
}

fn local_to_global(mat: &M3, v: V3, pos: V3) -> V3 {
    [
        mat[0] * v[0] + mat[1] * v[1] + mat[2] * v[2] + pos[0],
        mat[3] * v[0] + mat[4] * v[1] + mat[5] * v[2] + pos[1],
        mat[6] * v[0] + mat[7] * v[1] + mat[8] * v[2] + pos[2],
    ]
}

/// A prism face's global outward normal and vertices.
fn hfield_face_global(prism: &Obj, hf: &HFieldPrism, f: usize) -> (V3, Vec<V3>) {
    let n = mat_vec(&prism.mat, hfield_face_normal(hf, f));
    let gv = hfield_face_verts(f)
        .iter()
        .map(|&i| local_to_global(&prism.mat, prism.prism[i], prism.pos))
        .collect();
    (n, gv)
}

/// The other object's deepest point along `-n` (swollen by its margin),
/// its vertex index, and its signed distance to the plane through `p0`
/// less the prism's margin.
fn hfield_deepest_support(
    other: &mut Obj,
    n: V3,
    p0: V3,
    margin_other: f64,
    margin_prism: f64,
) -> (V3, i32, f64) {
    let dir = [-n[0], -n[1], -n[2]];
    let mut x = other.support(dir);
    let vi = other.vertindex;
    if margin_other > 0.0 {
        x = add_scl(x, dir, margin_other);
    }
    (x, vi, dot(sub(x, p0), n) - margin_prism)
}

/// Probes whether the other object straddles the face's centroid, by
/// interpolating between its deepest support and a second one tilted
/// toward the centroid: the witness and distance when it penetrates the
/// face within `max_depth`.
#[allow(clippy::too_many_arguments)]
fn hfield_straddle_probe(
    other: &mut Obj,
    gv: &[V3],
    n: V3,
    x_supp: V3,
    c_other: V3,
    margin_other: f64,
    margin_prism: f64,
    margin_tol: f64,
    max_depth: f64,
) -> Option<(V3, f64)> {
    let nvert = gv.len();
    let mut fc = [0.0; 3];
    for v in gv {
        fc = add(fc, *v);
    }
    fc = scl(fc, 1.0 / nvert as f64);

    // The unit tangent in the face from the support toward the centroid.
    let mut t = sub(fc, x_supp);
    t = add_scl(t, n, -dot(t, n));
    let tlen = normalize(&mut t);
    if tlen < MINVAL {
        return None;
    }
    let mut dir = [0.0; 3];
    for i in 0..3 {
        dir[i] = -n[i] + PROBE_TILT * t[i];
    }
    normalize(&mut dir);
    let mut x2 = other.support(dir);
    if margin_other > 0.0 {
        x2 = add_scl(x2, dir, margin_other);
    }
    let span = sub(x2, x_supp);
    let denom = dot(span, t);
    if denom <= MINVAL || tlen > denom + DIST_TOL {
        return None;
    }
    let alpha = (tlen / denom).min(1.0);
    let p_interp = add_scl(x_supp, span, alpha);
    let rel_c = sub(p_interp, c_other);
    if dot(rel_c, n) > margin_tol {
        return None;
    }
    let dist = dot(sub(p_interp, gv[0]), n) - margin_prism;
    if dist >= 0.0 || -dist > max_depth {
        return None;
    }
    Some((add_scl(fc, n, margin_prism + dist), dist))
}

/// Projects a hit on a cut wall or concave seam onto the shallowest valid
/// exterior face of the prism. With `supp_only` the other object's support
/// along the face must lie inside the face. False when nothing is
/// recovered.
#[allow(clippy::too_many_arguments)]
fn hfield_project_exterior(
    prism: &mut Obj,
    hf: &HFieldPrism,
    mark: i32,
    other: &mut Obj,
    n_epa: V3,
    depth: f64,
    x_prism_out: &mut V3,
    x_other_out: &mut V3,
    dist_out: &mut f64,
    n_out: &mut V3,
    supp_only: bool,
) -> bool {
    let x_prism_orig = *x_prism_out;
    let x_other_orig = *x_other_out;
    let margin_prism = prism.margin / 2.0;
    let margin_other = if other.is_geom() {
        other.margin / 2.0
    } else {
        0.0
    };
    let margin_tol = margin_prism + margin_other + DIST_TOL;
    let max_fallback_depth = DEPTH_RATIO_MAX * depth + margin_tol;

    // The exterior faces, or only the top or bottom when the simplex lies
    // on it.
    let mut cand = hf.facemask;
    if HFIELD_FACE_MASK[0] & mark == mark {
        cand &= 0x1;
    } else if HFIELD_FACE_MASK[1] & mark == mark {
        cand &= 0x2;
    }
    let c_other = other.center();

    let mut best_face: i32 = -1;
    let mut best_other_vi: i32 = -1;
    let mut best_score = 0.0;
    let mut best_other_vert = [0.0; 3];

    for f in 0..5 {
        if cand & (1 << f) == 0 {
            continue;
        }
        let (n, gv) = hfield_face_global(prism, hf, f);

        // The other object must cross the face's plane.
        let x_ext = other.support(n);
        if dot(sub(x_ext, gv[0]), n) + margin_other - margin_prism < -DIST_TOL {
            continue;
        }

        // Its deepest point along -n is taken when inside the face and
        // behind EPA's cut plane.
        let (x_supp, supp_vi, mut score) =
            hfield_deepest_support(other, n, gv[0], margin_other, margin_prism);
        if score >= 0.0 {
            continue;
        }
        let mut x_other = x_supp;
        let mut use_supp = hfield_point_in_face_prism(x_other, &gv, n, DIST_TOL);
        if use_supp {
            let wdiff = sub(x_other, x_prism_orig);
            if dot(wdiff, n_epa) > margin_tol {
                use_supp = false;
            }
        }

        let dist;
        if use_supp {
            dist = score;
        } else if !supp_only
            && -score <= max_fallback_depth
            && hfield_point_in_face_prism(x_other_orig, &gv, n, DIST_TOL)
        {
            // EPA's witness lies inside the face.
            let rel_c = sub(x_other_orig, c_other);
            if dot(rel_c, n) > margin_tol {
                continue;
            }
            x_other = x_other_orig;
            dist = dot(sub(x_other, gv[0]), n) - margin_prism;
            if dist >= 0.0 {
                continue;
            }
            score = dist;
        } else if !supp_only && -score <= max_fallback_depth {
            // A wide object straddling the face, its support a far corner.
            match hfield_straddle_probe(
                other,
                &gv,
                n,
                x_supp,
                c_other,
                margin_other,
                margin_prism,
                margin_tol,
                max_fallback_depth,
            ) {
                Some((x, dd)) => {
                    x_other = x;
                    dist = dd;
                    score = dd;
                }
                None => continue,
            }
        } else {
            continue;
        }

        if best_face < 0 || score > best_score {
            best_face = f as i32;
            best_other_vi = supp_vi;
            best_other_vert = x_supp;
            best_score = score;
            *dist_out = dist;
            *x_other_out = x_other;
            *x_prism_out = add_scl(x_other, n, -dist);
            *n_out = n;
        }
    }

    // Buried: the other object is centred over this prism below its top
    // and above its bottom, so it leaves through the top.
    if best_face < 0 && cand & 0x1 != 0 {
        let (n, gv) = hfield_face_global(prism, hf, 0);
        let allow = if !supp_only {
            dot(sub(c_other, gv[0]), n) <= margin_tol
        } else {
            let x_ext = other.support(n);
            dot(sub(x_ext, gv[0]), n) + margin_other - margin_prism < -DIST_TOL
        };
        let mut above_bottom = true;
        if allow && hf.facemask & 0x2 != 0 {
            let (n_bot, gv_bot) = hfield_face_global(prism, hf, 1);
            if dot(sub(c_other, gv_bot[0]), n_bot) > margin_tol {
                above_bottom = false;
            }
        }
        if allow && above_bottom && hfield_point_in_face_prism(c_other, &gv, n, DIST_TOL) {
            let (x, vi, dist) = hfield_deepest_support(other, n, gv[0], margin_other, margin_prism);
            *x_other_out = x;
            if dist < 0.0 {
                best_face = 0;
                best_other_vi = vi;
                best_other_vert = x;
                *dist_out = dist;
                *x_prism_out = add_scl(x, n, -dist);
                *n_out = n;
            }
        }
    }

    if best_face < 0 {
        return false;
    }

    // The support simplices become the projected face, for face clipping.
    let best_vert = hfield_face_verts(best_face as usize);
    prism.nsupp = 3;
    for i in 0..3 {
        let vi = best_vert[i];
        prism.suppind[i] = vi as i32;
        prism.supp[i] = local_to_global(&prism.mat, prism.prism[vi], prism.pos);
    }
    if best_other_vi >= 0 {
        other.nsupp = 1;
        other.suppind[0] = best_other_vi;
        other.supp[0] = best_other_vert;
    } else if other.is_geom() && other.ty == GeomType::Capsule {
        other.nsupp = 1;
        other.suppind[0] = -1;
        other.supp[0] = *x_other_out;
    } else {
        other.nsupp = 0;
    }
    true
}

/// Whether the prism's vertex column `k` is one of the field's four
/// corners.
fn hfield_is_outer_corner(prism: &Obj, k: usize) -> bool {
    let (nrow, ncol) = (prism.hfield_nrow as i32, prism.hfield_ncol as i32);
    let (r, c, tri) = hfield_prism_coords(prism.prism_id, prism.hfield_ncol - 1);
    let vr = r + if tri == 0 {
        (k != 1) as i32
    } else {
        (k == 2) as i32
    };
    let vc = c + if tri == 0 {
        (k == 2) as i32
    } else {
        (k != 0) as i32
    };
    (vr == 0 || vr == nrow - 1) && (vc == 0 || vc == ncol - 1)
}

/// Classifies the prism's simplex (a vertex mask) against EPA's outward
/// unit normal.
fn hfield_classify_feature(
    prism: &Obj,
    hf: &HFieldPrism,
    mark: i32,
    n: V3,
    ccd_tol: f64,
) -> ConClass {
    let mut dim = 0;
    let mut v0: i32 = -1;
    for v in 0..6 {
        if mark & (1 << v) != 0 {
            if v0 < 0 {
                v0 = v;
            }
            dim += 1;
        }
    }
    if dim == 0 {
        return ConClass::Valid;
    }
    if dim == 4 {
        return ConClass::Project;
    }
    let v0 = v0 as usize;

    // The faces that hold the whole simplex.
    let mut common = 0;
    for f in 0..5 {
        if HFIELD_FACE_MASK[f] & mark == mark {
            common |= 1 << f;
        }
    }
    let local_n = mat_t_vec(&prism.mat, n);
    // EPA's angular error near perpendicular goes as the root of its
    // tolerance.
    let perp_tol = ANG_TOL.max((1e-2f64).min(ccd_tol.max(0.0).sqrt()));
    let ext = common & hf.facemask;

    if dim == 3 {
        return if ext != 0
            && dot(local_n, hfield_face_normal(hf, hfield_face_index(ext))) >= 1.0 - ANG_TOL
        {
            ConClass::Valid
        } else {
            ConClass::Project
        };
    }

    if dim == 2 {
        let top = mark >> 3;
        let bot = mark & HFIELD_FACE_MASK[1];
        // A side wall's diagonal.
        if top != 0 && bot != 0 && top != bot {
            return if ext != 0
                && dot(local_n, hfield_face_normal(hf, hfield_face_index(ext))) >= 1.0 - ANG_TOL
            {
                ConClass::Valid
            } else {
                ConClass::Project
            };
        }
        // The edge between the two common faces.
        if ext == common {
            return ConClass::Valid;
        }
        if ext == 0 {
            return ConClass::Project;
        }
        let f = hfield_face_index(ext);
        let ndn = dot(local_n, hfield_face_normal(hf, f));
        if ndn <= perp_tol {
            return ConClass::Project;
        }
        if ndn >= 1.0 - ANG_TOL {
            return ConClass::Valid;
        }
        // Between the exterior face and an internal wall: the normal must
        // lean outward across the wall's edge.
        if f == 0 {
            let s = hfield_face_index(common & 0x1c);
            let (c, leaned) = hfield_seam_edge_cliff(prism, hf, s, local_n);
            return if leaned { c } else { ConClass::Project };
        }
        if f == 1 {
            let s = hfield_face_index(common & 0x1c);
            let (seam, _) = hfield_bottom_edge_cliff(prism, hf, s, local_n);
            return if seam {
                ConClass::Seam
            } else {
                ConClass::Project
            };
        }
        // A vertical edge between a rim wall and an internal wall: real
        // only at the field's corners.
        return if hfield_is_outer_corner(prism, v0 % 3) {
            ConClass::Valid
        } else {
            ConClass::Seam
        };
    }

    // A vertex: valid when an exterior face at it faces the normal without
    // a seam cliff.
    const PREV: [usize; 3] = [2, 0, 1];
    let k = v0 % 3;
    let (s1, s2) = (2 + k, 2 + PREV[k]);
    let mut saw_seam = false;
    for f in 0..5 {
        if ext & (1 << f) == 0 {
            continue;
        }
        let fnrm = hfield_face_normal(hf, f);
        let ndn = dot(local_n, fnrm);
        if ndn <= perp_tol {
            continue;
        }
        if ndn >= 1.0 - ANG_TOL {
            return ConClass::Valid;
        }
        if f >= 2 {
            if !saw_seam
                && (hfield_is_outer_corner(prism, k)
                    || (-fnrm[1] * local_n[0] + fnrm[0] * local_n[1]).abs() <= ANG_TOL)
            {
                return ConClass::Valid;
            }
            saw_seam = true;
            continue;
        }
        let cliff = if f == 0 {
            let (c1, l1) = hfield_seam_edge_cliff(prism, hf, s1, local_n);
            let (c2, l2) = hfield_seam_edge_cliff(prism, hf, s2, local_n);
            if l1 || l2 {
                if c1 > c2 {
                    c1
                } else {
                    c2
                }
            } else {
                ConClass::Project
            }
        } else {
            let (seam1, l1) = hfield_bottom_edge_cliff(prism, hf, s1, local_n);
            // MuJoCo's `||` does not look at the second edge once the first
            // is a seam, which also leaves its lean flag unset.
            let (seam2, l2) = if seam1 {
                (false, false)
            } else {
                hfield_bottom_edge_cliff(prism, hf, s2, local_n)
            };
            if seam1 || seam2 {
                ConClass::Seam
            } else if l1 || l2 {
                ConClass::Valid
            } else {
                ConClass::Project
            }
        };
        if cliff == ConClass::Valid {
            return ConClass::Valid;
        }
        saw_seam |= cliff == ConClass::Seam;
    }
    if saw_seam {
        ConClass::Seam
    } else {
        ConClass::Project
    }
}

/// `mjc_hfieldCheckAndProject`: moves a hit inside a height-field prism
/// onto an exterior face and rejects leans across coplanar seams. Updates
/// the witness points, the distance and the unit normal (first object to
/// second); false when the contact is rejected.
pub fn hfield_check_and_project<'a>(
    obj1: &mut Obj<'a>,
    obj2: &mut Obj<'a>,
    x1: &mut V3,
    x2: &mut V3,
    dist: &mut f64,
    normal: Option<&mut V3>,
    ccd_tol: f64,
) -> bool {
    let is_hf1 = obj1.is_prism();
    let is_hf2 = obj2.is_prism();
    if !is_hf1 && !is_hf2 {
        return true;
    }
    let (prism, other, x_prism, x_other) = if is_hf1 {
        (obj1, obj2, x1, x2)
    } else {
        (obj2, obj1, x2, x1)
    };

    let n;
    let depth;
    match normal.as_deref() {
        Some(nrm) if dot(*nrm, *nrm) > MINVAL => {
            n = if is_hf1 { *nrm } else { scl(*nrm, -1.0) };
            depth = -*dist;
        }
        _ => {
            let mut d = sub(*x_prism, *x_other);
            depth = normalize(&mut d);
            n = d;
        }
    }
    if depth < MINVAL {
        return true;
    }

    let (nrow, ncol) = (prism.hfield_nrow as i32, prism.hfield_ncol as i32);
    let (r, c, tri) = hfield_prism_coords(prism.prism_id, prism.hfield_ncol - 1);
    let mut hf = HFieldPrism {
        tri_n: tri_normal(&[prism.prism[3], prism.prism[4], prism.prism[5]]),
        tri,
        // The top and the bottom are always exterior.
        facemask: 0x3,
    };
    if tri == 0 {
        hf.facemask |= ((c == 0) as i32) << 2 | ((r == nrow - 2) as i32) << 4;
    } else {
        hf.facemask |= ((r == 0) as i32) << 2 | ((c == ncol - 2) as i32) << 3;
    }

    let mut mark = 0;
    for k in 0..prism.nsupp {
        mark |= 1 << prism.suppind[k];
    }
    let feature = hfield_classify_feature(prism, &hf, mark, n, ccd_tol);
    if feature == ConClass::Valid {
        return true;
    }
    let mut n_proj = [0.0; 3];
    let ok = hfield_project_exterior(
        prism,
        &hf,
        mark,
        other,
        n,
        depth,
        x_prism,
        x_other,
        dist,
        &mut n_proj,
        feature == ConClass::Seam,
    );
    if ok {
        if let Some(nrm) = normal {
            *nrm = if is_hf1 { n_proj } else { scl(n_proj, -1.0) };
        }
    }
    ok
}

/// `hfieldBoundsToSubgrid`: the cells `[rmin, rmax) x [cmin, cmax)` under a
/// box (min, max) given in the field's frame; `None` when it misses the
/// field.
pub fn hfield_bounds_to_subgrid(
    size: [f64; 4],
    nrow: usize,
    ncol: usize,
    aamm: &[f64; 6],
) -> Option<(usize, usize, usize, usize)> {
    let nr = nrow as i64 - 1;
    let nc = ncol as i64 - 1;
    if nr < 1 || nc < 1 {
        return None;
    }
    if aamm[0] > size[0]
        || aamm[3] < -size[0]
        || aamm[1] > size[1]
        || aamm[4] < -size[1]
        || aamm[2] > size[2]
        || aamm[5] < -size[3]
    {
        return None;
    }
    let mut cmin = ((aamm[0] + size[0]) / (2.0 * size[0]) * nc as f64)
        .floor()
        .max(0.0) as i64;
    let mut cmax = ((aamm[3] + size[0]) / (2.0 * size[0]) * nc as f64)
        .ceil()
        .min(nc as f64) as i64;
    let mut rmin = ((aamm[1] + size[1]) / (2.0 * size[1]) * nr as f64)
        .floor()
        .max(0.0) as i64;
    let mut rmax = ((aamm[4] + size[1]) / (2.0 * size[1]) * nr as f64)
        .ceil()
        .min(nr as f64) as i64;
    // A box exactly on a grid line still gets its cells.
    if cmin == cmax {
        if cmin > 0 {
            cmin -= 1;
        }
        if cmax < nc {
            cmax += 1;
        }
    }
    if rmin == rmax {
        if rmin > 0 {
            rmin -= 1;
        }
        if rmax < nr {
            rmax += 1;
        }
    }
    Some((
        rmin as usize,
        rmax.max(0) as usize,
        cmin as usize,
        cmax.max(0) as usize,
    ))
}

/// `areHFieldPrismsAdjacent`: the same prism or prisms of neighbouring
/// cells.
pub fn hfield_prisms_adjacent(nc: usize, pa: i32, pb: i32) -> bool {
    if pa < 0 || pb < 0 {
        return false;
    }
    if pa == pb {
        return true;
    }
    let (ra, ca, _) = hfield_prism_coords(pa, nc);
    let (rb, cb, _) = hfield_prism_coords(pb, nc);
    let (dr, dc) = (ra - rb, ca - cb);
    (-1..=1).contains(&dr) && (-1..=1).contains(&dc)
}

/// `mjc_dedupeTol2`: the squared distance under which contacts of two
/// pieces are one, a thousandth of the smaller bounding radius.
pub fn dedupe_tol2(r1: f64, r2: f64) -> f64 {
    let r = if r1 > 0.0 && r2 > 0.0 {
        r1.min(r2)
    } else {
        r1.max(r2)
    };
    let tol = 1e-3 * r;
    tol * tol
}

/// `mjc_dedupePreContact`: whether contact `b` (distance, position,
/// normal) duplicates `a`; `a` then keeps the smaller of the two in that
/// order, so merging does not depend on the order they come in.
pub fn dedupe_pre_contact(
    a: &mut (f64, V3, V3),
    b: &(f64, V3, V3),
    tol2: f64,
    adjacent: bool,
) -> bool {
    let diff = sub(a.1, b.1);
    if dot(diff, diff) > tol2 {
        return false;
    }
    let cos_tol = if adjacent { 1.0 - 1e-2 } else { 1.0 - 1e-4 };
    if dot(a.2, b.2) <= cos_tol {
        return false;
    }
    let mut cmp = if b.0 != a.0 {
        if b.0 < a.0 {
            -1
        } else {
            1
        }
    } else {
        0
    };
    for i in 0..3 {
        if cmp == 0 && b.1[i] != a.1[i] {
            cmp = if b.1[i] < a.1[i] { -1 } else { 1 };
        }
    }
    for i in 0..3 {
        if cmp == 0 && b.2[i] != a.2[i] {
            cmp = if b.2[i] < a.2[i] { -1 } else { 1 };
        }
    }
    if cmp < 0 {
        *a = *b;
    }
    true
}
