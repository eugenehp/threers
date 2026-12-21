//! The Finite Cell Method quadrature of an interpolated flex's cells
//! (user_flexcomp.cc: mjCFlex::ComputeCellEmpty, NodeMassWeight and the
//! helpers they use). A cell of the node grid that the mesh fills only
//! partly gets one multiplier per composite Gauss-Legendre point
//! (cell_alphas), fitted to the exact Legendre moments of the mesh's
//! volume inside the cell; a cell the mesh does not reach is empty.

use super::math::V3;

/// kFcmSubdiv, kFcmAlphaMin, kFcmMassMin, kSliverMargin.
pub const FCM_SUBDIV: usize = 2;
const FCM_ALPHA_MIN: f64 = 1e-6;
const FCM_MASS_MIN: f64 = 2e-2;
const SLIVER_MARGIN: f64 = 0.02;
const MINVAL: f64 = 1e-15;

/// What ComputeCellEmpty leaves on the flex: cell_empty, cell_full,
/// cell_vol, cell_alphas (empty for a full cell).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fcm {
    pub empty: Vec<bool>,
    pub full: Vec<bool>,
    pub vol: Vec<f64>,
    pub alphas: Vec<Vec<f64>>,
}

/// FcmCacheSig: the geometry quantised to 1e-9 of the box, under which
/// MuJoCo's cache hands a later flex (or the same flex's compile after its
/// flexcomp) the first result worked out.
#[derive(Debug, Clone, PartialEq)]
pub struct Sig {
    fdim: usize,
    order: usize,
    cellcount: [usize; 3],
    ne: usize,
    aspect: [(i32, i64); 3],
    submicron_scale: (i32, i64),
    elems: Vec<usize>,
    coords: Vec<i64>,
}

/// The results kept by signature, in the order they were worked out
/// (mjCCache, as far as ComputeCellEmpty uses it; one per model here).
pub type Cache = Vec<(Sig, Fcm)>;

fn llround(x: f64) -> i64 {
    x.round() as i64
}

/// std::frexp for a positive finite number: x = m * 2^exp, m in [0.5, 1).
fn frexp(x: f64) -> (f64, i32) {
    if x == 0.0 || !x.is_finite() {
        return (x, 0);
    }
    let bits = x.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32;
    if e == 0 {
        // subnormal: scale up first
        let (m, ex) = frexp(x * 18014398509481984.0);
        return (m, ex - 54);
    }
    let m = f64::from_bits((bits & !(0x7ffu64 << 52)) | (1022u64 << 52));
    (m, e - 1022)
}

/// QuantizePositive.
fn quantize_positive(x: f64) -> (i32, i64) {
    let (m, mut exp) = frexp(x);
    let mut sig = llround(m * 1e9);
    if sig >= 1_000_000_000 {
        sig = 500_000_000;
        exp += 1;
    }
    (exp, sig)
}

/// BuildFcmCacheSig; None where MuJoCo skips the cache.
pub fn sig(
    vpos: &[V3],
    elems: &[usize],
    fdim: usize,
    order: usize,
    cellcount: [usize; 3],
    minmax: &[f64; 6],
) -> Option<Sig> {
    if !(1..=3).contains(&fdim) {
        return None;
    }
    let dx = minmax[3] - minmax[0];
    let dy = minmax[4] - minmax[1];
    let dz = minmax[5] - minmax[2];
    if !dx.is_finite()
        || !dy.is_finite()
        || !dz.is_finite()
        || dx <= MINVAL
        || dy <= MINVAL
        || dz <= MINVAL
    {
        return None;
    }
    let max_ext = dx.max(dy).max(dz);
    let nvpe = fdim + 1;
    let ne = elems.len() / nvpe;
    let max_vid = elems.iter().copied().max()?;
    let aspect = [
        quantize_positive(dx / max_ext),
        quantize_positive(dy / max_ext),
        quantize_positive(dz / max_ext),
    ];
    let submicron_scale = if fdim >= 2 && max_ext < 1e-6 {
        quantize_positive(max_ext)
    } else {
        (0, 0)
    };
    let inv_d = [1.0 / dx, 1.0 / dy, 1.0 / dz];
    let mut out_elems = Vec::with_capacity(ne * nvpe);
    let mut coords = Vec::new();
    let mut remap = vec![usize::MAX; max_vid + 1];
    let mut next_id = 0;
    for e in 0..ne {
        let mut vids: Vec<usize> = elems[e * nvpe..(e + 1) * nvpe].to_vec();
        if fdim == 3 {
            vids.sort();
        }
        for &vid in &vids {
            let mut rid = remap[vid];
            if rid == usize::MAX {
                let mut qc = [0i64; 3];
                for d in 0..3 {
                    let u = (vpos[vid][d] - minmax[d]) * inv_d[d];
                    if !u.is_finite() || u.abs() > 1e8 {
                        return None;
                    }
                    qc[d] = llround(u * 1e9);
                }
                rid = next_id;
                next_id += 1;
                remap[vid] = rid;
                coords.extend_from_slice(&qc);
            }
            out_elems.push(rid);
        }
    }
    Some(Sig {
        fdim,
        order: order.max(1),
        cellcount,
        ne,
        aspect,
        submicron_scale,
        elems: out_elems,
        coords,
    })
}

/// quadratureGaussLegendre: the rule of 'order' points on [a, b], in
/// MuJoCo's order of points.
pub fn gauss_legendre(points: &mut [f64], weights: &mut [f64], order: usize, a: f64, b: f64) {
    let p0 = (a + b) / 2.0;
    let dpdx = (b - a) / 2.0;
    match order {
        1 => {
            points[0] = p0;
            weights[0] = 2.0 * dpdx;
        }
        2 => {
            points[0] = -dpdx / 3f64.sqrt() + p0;
            points[1] = dpdx / 3f64.sqrt() + p0;
            weights[0] = dpdx;
            weights[1] = dpdx;
        }
        3 => {
            points[0] = p0;
            points[1] = -dpdx * (3.0f64 / 5.0).sqrt() + p0;
            points[2] = dpdx * (3.0f64 / 5.0).sqrt() + p0;
            weights[0] = 8.0 / 9.0 * dpdx;
            weights[1] = 5.0 / 9.0 * dpdx;
            weights[2] = 5.0 / 9.0 * dpdx;
        }
        4 => {
            let s30 = 30.0f64.sqrt();
            let x1 = ((3.0 - 2.0 * (6.0f64 / 5.0).sqrt()) / 7.0).sqrt();
            let x2 = ((3.0 + 2.0 * (6.0f64 / 5.0).sqrt()) / 7.0).sqrt();
            let w1 = (18.0 + s30) / 36.0 * dpdx;
            let w2 = (18.0 - s30) / 36.0 * dpdx;
            points[0] = -dpdx * x2 + p0;
            points[1] = -dpdx * x1 + p0;
            points[2] = dpdx * x1 + p0;
            points[3] = dpdx * x2 + p0;
            weights[0] = w2;
            weights[1] = w1;
            weights[2] = w1;
            weights[3] = w2;
        }
        5 => {
            let s70 = 70.0f64.sqrt();
            let x1 = (5.0 - 2.0 * (10.0f64 / 7.0).sqrt()).sqrt() / 3.0;
            let x2 = (5.0 + 2.0 * (10.0f64 / 7.0).sqrt()).sqrt() / 3.0;
            let w0 = (128.0 / 225.0) * dpdx;
            let w1 = (322.0 + 13.0 * s70) / 900.0 * dpdx;
            let w2 = (322.0 - 13.0 * s70) / 900.0 * dpdx;
            points[0] = p0;
            points[1] = -dpdx * x1 + p0;
            points[2] = dpdx * x1 + p0;
            points[3] = -dpdx * x2 + p0;
            points[4] = dpdx * x2 + p0;
            weights[0] = w0;
            weights[1] = w1;
            weights[2] = w1;
            weights[3] = w2;
            weights[4] = w2;
        }
        8 => {
            const KX: [f64; 4] = [
                0.183434642495649805,
                0.525532409916328986,
                0.796666477413626740,
                0.960289856497536232,
            ];
            const KW: [f64; 4] = [
                0.362683783378361983,
                0.313706645877887287,
                0.222381034453374471,
                0.101228536290376259,
            ];
            for i in 0..4 {
                points[2 * i] = -dpdx * KX[i] + p0;
                points[2 * i + 1] = dpdx * KX[i] + p0;
                weights[2 * i] = KW[i] * dpdx;
                weights[2 * i + 1] = KW[i] * dpdx;
            }
        }
        _ => panic!("Unsupported integration order {order} (expected 1, 2, 3, 4, 5, or 8)."),
    }
}

/// CompositeGaussLegendre: kFcmSubdiv panels of order + 1 points on [0, 1].
pub fn composite_gauss_legendre(order: usize) -> (Vec<f64>, Vec<f64>) {
    let nbasis = order + 1;
    let mut qpts = vec![0.0; FCM_SUBDIV * nbasis];
    let mut qwts = vec![0.0; FCM_SUBDIV * nbasis];
    for sub in 0..FCM_SUBDIV {
        gauss_legendre(
            &mut qpts[sub * nbasis..(sub + 1) * nbasis],
            &mut qwts[sub * nbasis..(sub + 1) * nbasis],
            nbasis,
            sub as f64 / FCM_SUBDIV as f64,
            (sub + 1) as f64 / FCM_SUBDIV as f64,
        );
    }
    (qpts, qwts)
}

fn dot3(a: &V3, b: &V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// mjuu_crossvec.
fn crossvec(b: &V3, c: &V3) -> V3 {
    [
        b[1] * c[2] - b[2] * c[1],
        b[2] * c[0] - b[0] * c[2],
        b[0] * c[1] - b[1] * c[0],
    ]
}

fn min3(a: f64, b: f64, c: f64) -> f64 {
    a.min(b).min(c)
}

fn max3(a: f64, b: f64, c: f64) -> f64 {
    a.max(b).max(c)
}

/// TriangleIntersectsBox: separating axes of a triangle and a box.
fn triangle_intersects_box(v0: &V3, v1: &V3, v2: &V3, bmin: &V3, bmax: &V3) -> bool {
    let c = [
        0.5 * (bmin[0] + bmax[0]),
        0.5 * (bmin[1] + bmax[1]),
        0.5 * (bmin[2] + bmax[2]),
    ];
    let mut e = [
        0.5 * (bmax[0] - bmin[0]),
        0.5 * (bmax[1] - bmin[1]),
        0.5 * (bmax[2] - bmin[2]),
    ];
    let eps = 1e-9 * e[0].max(e[1]).max(e[2]).max(1e-6);
    e[0] += eps;
    e[1] += eps;
    e[2] += eps;
    let u0 = [v0[0] - c[0], v0[1] - c[1], v0[2] - c[2]];
    let u1 = [v1[0] - c[0], v1[1] - c[1], v1[2] - c[2]];
    let u2 = [v2[0] - c[0], v2[1] - c[1], v2[2] - c[2]];
    for d in 0..3 {
        let lo = min3(u0[d], u1[d], u2[d]);
        let hi = max3(u0[d], u1[d], u2[d]);
        if lo > e[d] || hi < -e[d] {
            return false;
        }
    }
    let f = [
        [u1[0] - u0[0], u1[1] - u0[1], u1[2] - u0[2]],
        [u2[0] - u1[0], u2[1] - u1[1], u2[2] - u1[2]],
        [u0[0] - u2[0], u0[1] - u2[1], u0[2] - u2[2]],
    ];
    for i in 0..3 {
        for fj in &f {
            let mut a = [0.0; 3];
            let i1 = (i + 1) % 3;
            let i2 = (i + 2) % 3;
            a[i1] = -fj[i2];
            a[i2] = fj[i1];
            let p0 = dot3(&a, &u0);
            let p1 = dot3(&a, &u1);
            let p2 = dot3(&a, &u2);
            let r = e[i1] * a[i1].abs() + e[i2] * a[i2].abs();
            if min3(p0, p1, p2) > r || max3(p0, p1, p2) < -r {
                return false;
            }
        }
    }
    let n = crossvec(&f[0], &f[1]);
    let d0 = dot3(&n, &u0);
    let r = e[0] * n[0].abs() + e[1] * n[1].abs() + e[2] * n[2].abs();
    d0.abs() <= r
}

/// TetCellData.
#[derive(Clone)]
struct Tet {
    v: [V3; 4],
    v0: V3,
    inv_m: [V3; 3],
    lo: V3,
    hi: V3,
    boundary_mask: u32,
}

/// PointInTet.
fn point_in_tet(x: &V3, tet: &Tet) -> bool {
    for d in 0..3 {
        if x[d] < tet.lo[d] || x[d] > tet.hi[d] {
            return false;
        }
    }
    let dx = [x[0] - tet.v0[0], x[1] - tet.v0[1], x[2] - tet.v0[2]];
    let l1 = dot3(&tet.inv_m[0], &dx);
    let l2 = dot3(&tet.inv_m[1], &dx);
    let l3 = dot3(&tet.inv_m[2], &dx);
    let l0 = 1.0 - l1 - l2 - l3;
    const BARY_TOL: f64 = -1e-7;
    l0 >= BARY_TOL && l1 >= BARY_TOL && l2 >= BARY_TOL && l3 >= BARY_TOL
}

/// TetIntersectsBox.
fn tet_intersects_box(v: [&V3; 4], tet: Option<&Tet>, bmin: &V3, bmax: &V3) -> bool {
    if triangle_intersects_box(v[0], v[1], v[2], bmin, bmax)
        || triangle_intersects_box(v[0], v[1], v[3], bmin, bmax)
        || triangle_intersects_box(v[0], v[2], v[3], bmin, bmax)
        || triangle_intersects_box(v[1], v[2], v[3], bmin, bmax)
    {
        return true;
    }
    if let Some(tet) = tet {
        let c = [
            0.5 * (bmin[0] + bmax[0]),
            0.5 * (bmin[1] + bmax[1]),
            0.5 * (bmin[2] + bmax[2]),
        ];
        if point_in_tet(&c, tet) {
            return true;
        }
    }
    false
}

/// EvalShiftedLegendre1D: P_r(2s - 1) and their antiderivatives from 0,
/// r = 0..4.
fn eval_shifted_legendre(s: f64) -> ([f64; 5], [f64; 5]) {
    let x = 2.0 * s - 1.0;
    let x2 = x * x;
    let mut p = [0.0; 5];
    p[0] = 1.0;
    p[1] = x;
    p[2] = 0.5 * (3.0 * x2 - 1.0);
    p[3] = 0.5 * x * (5.0 * x2 - 3.0);
    p[4] = 0.125 * (35.0 * x2 * x2 - 30.0 * x2 + 3.0);
    let p5 = 0.125 * x * (63.0 * x2 * x2 - 70.0 * x2 + 15.0);
    let int_p = [
        s,
        (p[2] - p[0]) / 6.0,
        (p[3] - p[1]) / 10.0,
        (p[4] - p[2]) / 14.0,
        (p5 - p[3]) / 18.0,
    ];
    (p, int_p)
}

/// BuildLegendreMomentProjector: H = V^T (V W V^T)^-1, from the moments
/// to the multipliers at the composite Gauss-Legendre points.
fn legendre_moment_projector(order: usize, qpts: &[f64], qwts: &[f64]) -> [[f64; 5]; 6] {
    let nbasis = order + 1;
    let nq_axis = FCM_SUBDIV * nbasis;
    let nmom = 2 * order + 1;
    let mut v = [[0.0; 6]; 5];
    for k in 0..nq_axis {
        let (p, _) = eval_shifted_legendre(qpts[k]);
        for r in 0..nmom {
            v[r][k] = p[r];
        }
    }
    let mut g = [[0.0; 10]; 5];
    for r in 0..nmom {
        for c in 0..nmom {
            let mut sum = 0.0;
            for k in 0..nq_axis {
                sum += qwts[k] * v[r][k] * v[c][k];
            }
            g[r][c] = sum;
        }
        g[r][nmom + r] = 1.0;
    }
    for i in 0..nmom {
        let mut piv = i;
        for r in i + 1..nmom {
            if g[r][i].abs() > g[piv][i].abs() {
                piv = r;
            }
        }
        if piv != i {
            g.swap(i, piv);
        }
        let inv_diag = 1.0 / g[i][i];
        for c in 0..2 * nmom {
            g[i][c] *= inv_diag;
        }
        for r in 0..nmom {
            if r == i {
                continue;
            }
            let factor = g[r][i];
            for c in 0..2 * nmom {
                g[r][c] -= factor * g[i][c];
            }
        }
    }
    let mut h = [[0.0; 5]; 6];
    for k in 0..nq_axis {
        for r in 0..nmom {
            let mut sum = 0.0;
            for c in 0..nmom {
                sum += v[c][k] * g[c][nmom + r];
            }
            h[k][r] = sum;
        }
    }
    h
}

/// ClipPolygonAxis: a convex polygon cut by sign * p[axis] <= sign * bound.
fn clip_polygon_axis(
    in_pts: &[V3; 16],
    n_in: usize,
    axis: usize,
    bound: f64,
    sign: f64,
    out_pts: &mut [V3; 16],
) -> usize {
    if n_in < 3 {
        return 0;
    }
    let mut n_out = 0;
    let mut d_prev = sign * (in_pts[n_in - 1][axis] - bound);
    for i in 0..n_in {
        let p_prev = &in_pts[(i + n_in - 1) % n_in];
        let p_curr = &in_pts[i];
        let d_curr = sign * (p_curr[axis] - bound);
        if d_curr <= 0.0 {
            if d_prev > 0.0 {
                let t = d_prev / (d_prev - d_curr);
                for d in 0..3 {
                    out_pts[n_out][d] = p_prev[d] + t * (p_curr[d] - p_prev[d]);
                }
                out_pts[n_out][axis] = bound;
                n_out += 1;
            }
            out_pts[n_out] = *p_curr;
            n_out += 1;
        } else if d_prev <= 0.0 {
            let t = d_prev / (d_prev - d_curr);
            for d in 0..3 {
                out_pts[n_out][d] = p_prev[d] + t * (p_curr[d] - p_prev[d]);
            }
            out_pts[n_out][axis] = bound;
            n_out += 1;
        }
        d_prev = d_curr;
    }
    n_out
}

/// The Duffy rules AccumulateClippedTetMoments integrates with.
struct Duffy {
    pts: Vec<f64>,
    wts: Vec<f64>,
    cap_pts: Vec<f64>,
    cap_wts: Vec<f64>,
}

type Moments = [[[f64; 5]; 5]; 5];

/// The t and u clips of a polygon held in buf0 (result in buf0 again).
fn clip_tu(buf0: &mut [V3; 16], n: usize, buf1: &mut [V3; 16]) -> usize {
    let n = clip_polygon_axis(buf0, n, 1, 0.0, -1.0, buf1);
    let n = clip_polygon_axis(buf1, n, 1, 1.0, 1.0, buf0);
    let n = clip_polygon_axis(buf0, n, 2, 0.0, -1.0, buf1);
    clip_polygon_axis(buf1, n, 2, 1.0, 1.0, buf0)
}

/// integrate_clipped_poly: the flux of the Legendre antiderivatives
/// through a clipped face, fanned into triangles.
fn integrate_clipped_poly(
    poly: &[V3; 16],
    npoly: usize,
    on_s1_cap: bool,
    sign_weight: f64,
    nmom: usize,
    q: &Duffy,
    m: &mut Moments,
) {
    if npoly < 3 {
        return;
    }
    let (q_pts, q_wts) = if on_s1_cap {
        (&q.cap_pts, &q.cap_wts)
    } else {
        (&q.pts, &q.wts)
    };
    let nq = q_pts.len();
    let p0 = &poly[0];
    let mut mm = 1;
    while mm + 1 < npoly {
        let p1 = &poly[mm];
        let p2 = &poly[mm + 1];
        mm += 1;
        let nx = (p1[1] - p0[1]) * (p2[2] - p0[2]) - (p1[2] - p0[2]) * (p2[1] - p0[1]);
        if nx.abs() <= 1e-16 {
            continue;
        }
        let flux_scale = sign_weight * nx;
        for ia in 0..nq {
            let alpha = q_pts[ia];
            let wa = flux_scale * alpha * q_wts[ia];
            let c0 = 1.0 - alpha;
            for ib in 0..nq {
                let beta = q_pts[ib];
                let w = wa * q_wts[ib];
                let c1 = alpha * (1.0 - beta);
                let c2 = alpha * beta;
                let t = c0 * p0[1] + c1 * p1[1] + c2 * p2[1];
                let u = c0 * p0[2] + c1 * p1[2] + c2 * p2[2];
                let (pt, _) = eval_shifted_legendre(t);
                let (pu, _) = eval_shifted_legendre(u);
                if on_s1_cap {
                    for b in 0..nmom {
                        let wb = w * pt[b];
                        for c in 0..nmom {
                            m[0][b][c] += wb * pu[c];
                        }
                    }
                } else {
                    let s = c0 * p0[0] + c1 * p1[0] + c2 * p2[0];
                    let (_, int_ps) = eval_shifted_legendre(s);
                    for a in 0..nmom {
                        let wa_s = w * int_ps[a];
                        for b in 0..nmom {
                            let wab = wa_s * pt[b];
                            for c in 0..nmom {
                                m[a][b][c] += wab * pu[c];
                            }
                        }
                    }
                }
            }
        }
    }
}

/// AccumulateClippedTetMoments: the exact shifted Legendre moments of a
/// positively oriented tetrahedron (in the cell's unit coordinates)
/// clipped to the unit cube, by the divergence theorem over its faces.
fn accumulate_clipped_tet_moments(
    v: &[V3; 4],
    boundary_mask: u32,
    sign_weight: f64,
    nmom: usize,
    q: &Duffy,
    m: &mut Moments,
) {
    const CLIP_EPS: f64 = 1e-12;
    let (v0, v1, v2, v3) = (&v[0], &v[1], &v[2], &v[3]);
    let mn = |d: usize| v0[d].min(v1[d]).min(v2[d]).min(v3[d]);
    let mx = |d: usize| v0[d].max(v1[d]).max(v2[d]).max(v3[d]);
    let (min_s, max_s, min_t, max_t, min_u, max_u) = (mn(0), mx(0), mn(1), mx(1), mn(2), mx(2));
    if max_s <= CLIP_EPS
        || min_s >= 1.0 - CLIP_EPS
        || max_t <= CLIP_EPS
        || min_t >= 1.0 - CLIP_EPS
        || max_u <= CLIP_EPS
        || min_u >= 1.0 - CLIP_EPS
    {
        return;
    }
    // 1. the outward faces (v0, v2, v1), (v0, v1, v3), (v0, v3, v2), (v1, v2, v3)
    let faces: [[&V3; 3]; 4] = [[v0, v2, v1], [v0, v1, v3], [v0, v3, v2], [v1, v2, v3]];
    for (f, face) in faces.iter().enumerate() {
        let (a, b, c) = (face[0], face[1], face[2]);
        let min_fs = min3(a[0], b[0], c[0]);
        if boundary_mask & (1 << f) == 0 && min_fs < 1.0 - CLIP_EPS {
            continue;
        }
        if max3(a[0], b[0], c[0]) <= CLIP_EPS
            || min_fs >= 1.0 + CLIP_EPS
            || max3(a[1], b[1], c[1]) <= CLIP_EPS
            || min3(a[1], b[1], c[1]) >= 1.0 - CLIP_EPS
            || max3(a[2], b[2], c[2]) <= CLIP_EPS
            || min3(a[2], b[2], c[2]) >= 1.0 - CLIP_EPS
        {
            continue;
        }
        let nx = (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]);
        if nx.abs() <= 1e-16 {
            continue;
        }
        let mut buf0 = [[0.0; 3]; 16];
        let mut buf1 = [[0.0; 3]; 16];
        buf0[0] = *a;
        buf0[1] = *b;
        buf0[2] = *c;
        let mut n = 3;
        // a face in the s = 1 plane is integrated as part of the cap
        let max_fs = max3(a[0], b[0], c[0]);
        let on_s1_cap = min_fs >= 1.0 - CLIP_EPS && max_fs <= 1.0 + CLIP_EPS;
        if !on_s1_cap {
            n = clip_polygon_axis(&buf0, n, 0, 0.0, -1.0, &mut buf1);
            n = clip_polygon_axis(&buf1, n, 0, 1.0, 1.0, &mut buf0);
        }
        n = clip_tu(&mut buf0, n, &mut buf1);
        integrate_clipped_poly(&buf0, n, on_s1_cap, sign_weight, nmom, q, m);
    }
    // 2. the cap polygon on s = 1 when the tetrahedron straddles it
    if min_s < 1.0 - CLIP_EPS && max_s > 1.0 + CLIP_EPS {
        let verts = [v0, v1, v2, v3];
        let (mut idx_le, mut idx_gt) = ([0usize; 4], [0usize; 4]);
        let (mut n_le, mut n_gt) = (0, 0);
        for i in 0..4 {
            if verts[i][0] <= 1.0 {
                idx_le[n_le] = i;
                n_le += 1;
            } else {
                idx_gt[n_gt] = i;
                n_gt += 1;
            }
        }
        if n_le > 0 && n_gt > 0 {
            let edge_point = |i: usize, j: usize| -> V3 {
                let (pi, pj) = (verts[i], verts[j]);
                let t = (1.0 - pi[0]) / (pj[0] - pi[0]);
                [
                    1.0,
                    pi[1] + t * (pj[1] - pi[1]),
                    pi[2] + t * (pj[2] - pi[2]),
                ]
            };
            let mut buf0 = [[0.0; 3]; 16];
            let mut buf1 = [[0.0; 3]; 16];
            let mut n = 0;
            if n_le == 1 {
                for k in 0..3 {
                    buf0[n] = edge_point(idx_le[0], idx_gt[k]);
                    n += 1;
                }
            } else if n_gt == 1 {
                for k in 0..3 {
                    buf0[n] = edge_point(idx_le[k], idx_gt[0]);
                    n += 1;
                }
            } else {
                buf0[0] = edge_point(idx_le[0], idx_gt[0]);
                buf0[1] = edge_point(idx_le[0], idx_gt[1]);
                buf0[2] = edge_point(idx_le[1], idx_gt[1]);
                buf0[3] = edge_point(idx_le[1], idx_gt[0]);
                n = 4;
            }
            // outward normal +e_s: positive area in (t, u)
            let mut area2 = 0.0;
            let mut mm = 1;
            while mm + 1 < n {
                area2 += (buf0[mm][1] - buf0[0][1]) * (buf0[mm + 1][2] - buf0[0][2])
                    - (buf0[mm][2] - buf0[0][2]) * (buf0[mm + 1][1] - buf0[0][1]);
                mm += 1;
            }
            if area2 < 0.0 {
                let (mut i, mut j) = (1, n - 1);
                while i < j {
                    buf0.swap(i, j);
                    i += 1;
                    j -= 1;
                }
            }
            n = clip_tu(&mut buf0, n, &mut buf1);
            integrate_clipped_poly(&buf0, n, true, sign_weight, nmom, q, m);
        }
    }
}

/// IsClosedSurfaceMesh: a triangle mesh closed and consistently oriented
/// once coincident vertices are welded.
fn is_closed_surface_mesh(vpos: &[V3], elems: &[usize], ne: usize, minmax: &[f64; 6]) -> bool {
    if ne < 4 {
        return false;
    }
    let max_ext = (minmax[3] - minmax[0])
        .max(minmax[4] - minmax[1])
        .max(minmax[5] - minmax[2])
        .max(1e-6);
    let inv_tol = 1e9 / max_ext;
    let mut welded: std::collections::HashMap<[i64; 3], usize> = std::collections::HashMap::new();
    let mut weld = |vid: usize| -> usize {
        let q = [
            llround((vpos[vid][0] - minmax[0]) * inv_tol),
            llround((vpos[vid][1] - minmax[1]) * inv_tol),
            llround((vpos[vid][2] - minmax[2]) * inv_tol),
        ];
        let next = welded.len();
        *welded.entry(q).or_insert(next)
    };
    let mut edge_counts: std::collections::HashMap<(usize, usize), (i32, i32)> =
        std::collections::HashMap::new();
    let mut n_nondegen = 0;
    for e in 0..ne {
        let w = [
            weld(elems[3 * e]),
            weld(elems[3 * e + 1]),
            weld(elems[3 * e + 2]),
        ];
        if w[0] == w[1] || w[1] == w[2] || w[2] == w[0] {
            continue;
        }
        n_nondegen += 1;
        for k in 0..3 {
            let (u, v) = (w[k], w[(k + 1) % 3]);
            let entry = edge_counts.entry((u.min(v), u.max(v))).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += if u < v { 1 } else { -1 };
        }
    }
    if n_nondegen < 4 {
        return false;
    }
    edge_counts
        .values()
        .all(|c| !(c.0 < 2 || c.0 % 2 != 0 || c.1 != 0))
}

/// TriCellData: a triangle's corners.
type Tri = [V3; 3];

/// TriangleWinding: the solid angle of a triangle seen from x over 4 pi,
/// 1 when x is on it.
fn triangle_winding(x: &V3, t: &Tri) -> f64 {
    let [ra, rb, rc] = t.map(|p| [p[0] - x[0], p[1] - x[1], p[2] - x[2]]);
    let (la, lb, lc) = (
        dot3(&ra, &ra).sqrt(),
        dot3(&rb, &rb).sqrt(),
        dot3(&rc, &rc).sqrt(),
    );
    let labc = la * lb * lc;
    if labc < 1e-30 {
        return 1.0;
    }
    let num = dot3(&ra, &crossvec(&rb, &rc));
    let (ab, bc, ca) = (dot3(&ra, &rb), dot3(&rb, &rc), dot3(&rc, &ra));
    let den = labc + ab * lc + bc * la + ca * lb;
    if num.abs() <= 1e-12 * labc {
        return if den <= 1e-12 * labc { 1.0 } else { 0.0 };
    }
    2.0 * num.atan2(den) / (4.0 * std::f64::consts::PI)
}

/// WindingBVHNode: a subtree's triangles as a dipole and a quadrupole
/// about their area-weighted centre.
struct WindingNode {
    p: V3,
    r_max: f64,
    a: V3,
    q: [V3; 3],
    child: Option<[usize; 2]>,
    range: std::ops::Range<usize>,
}

/// FastWindingBVH: the generalized winding number of a triangle soup by a
/// hierarchy of multipoles (Barill et al. 2018).
struct WindingBvh<'a> {
    tris: &'a [Tri],
    index: Vec<usize>,
    area: Vec<f64>,
    centroid: Vec<V3>,
    normal: Vec<V3>,
    nodes: Vec<WindingNode>,
}

impl<'a> WindingBvh<'a> {
    fn build(tris: &'a [Tri]) -> Self {
        let mut s = Self {
            tris,
            index: (0..tris.len()).collect(),
            area: Vec::new(),
            centroid: Vec::new(),
            normal: Vec::new(),
            nodes: Vec::new(),
        };
        for [a, b, c] in tris {
            s.centroid
                .push([0, 1, 2].map(|d| (a[d] + b[d] + c[d]) / 3.0));
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = crossvec(&ab, &ac);
            s.normal.push(n.map(|x| 0.5 * x));
            s.area.push(0.5 * dot3(&n, &n).sqrt());
        }
        if !tris.is_empty() {
            s.build_node(0, tris.len());
        }
        s
    }

    fn build_node(&mut self, begin: usize, end: usize) -> usize {
        let id = self.nodes.len();
        let mut w_sum = 0.0;
        let (mut p_sum, mut c_mean, mut a) = ([0.0; 3], [0.0; 3], [0.0; 3]);
        let (mut c_min, mut c_max) = ([1e30; 3], [-1e30; 3]);
        for &t in &self.index[begin..end] {
            let w = self.area[t];
            w_sum += w;
            for d in 0..3 {
                let c = self.centroid[t][d];
                p_sum[d] += w * c;
                c_mean[d] += c;
                a[d] += self.normal[t][d];
                c_min[d] = f64::min(c_min[d], c);
                c_max[d] = f64::max(c_max[d], c);
            }
        }
        let count = end - begin;
        let p = if w_sum > 1e-30 {
            p_sum.map(|x| x / w_sum)
        } else {
            c_mean.map(|x| x / count as f64)
        };
        let mut r2_max = 0.0;
        let mut q = [[0.0; 3]; 3];
        for &t in &self.index[begin..end] {
            for v in &self.tris[t] {
                let d = [v[0] - p[0], v[1] - p[1], v[2] - p[2]];
                r2_max = f64::max(r2_max, dot3(&d, &d));
            }
            for j in 0..3 {
                let dc = self.centroid[t][j] - p[j];
                for k in 0..3 {
                    q[j][k] += dc * self.normal[t][k];
                }
            }
        }
        self.nodes.push(WindingNode {
            p,
            r_max: r2_max.sqrt(),
            a,
            q,
            child: None,
            range: begin..end,
        });
        if count > 16 {
            let ext = [
                c_max[0] - c_min[0],
                c_max[1] - c_min[1],
                c_max[2] - c_min[2],
            ];
            let axis = if ext[1] > ext[0] && ext[1] >= ext[2] {
                1
            } else if ext[2] > ext[0] && ext[2] > ext[1] {
                2
            } else {
                0
            };
            if ext[axis] > 1e-20 {
                let centroid = &self.centroid;
                super::sdf_build::nth_element(&mut self.index[begin..end], count / 2, &|i, j| {
                    centroid[i][axis] < centroid[j][axis]
                });
                let mid = begin + count / 2;
                let left = self.build_node(begin, mid);
                let right = self.build_node(mid, end);
                self.nodes[id].child = Some([left, right]);
            }
        }
        id
    }

    fn evaluate(&self, x: &V3) -> f64 {
        if self.nodes.is_empty() {
            return 0.0;
        }
        // (on the surface: 1)
        self.evaluate_node(0, x).unwrap_or(1.0)
    }

    /// EvaluateNode, None on the surface.
    fn evaluate_node(&self, id: usize, x: &V3) -> Option<f64> {
        let node = &self.nodes[id];
        let d = [node.p[0] - x[0], node.p[1] - x[1], node.p[2] - x[2]];
        let r2 = dot3(&d, &d);
        // Far enough away (twice the subtree's radius), the multipoles.
        if r2 > 4.0 * node.r_max * node.r_max && r2 > 1e-30 {
            let inv_r = 1.0 / r2.sqrt();
            let inv_r2 = inv_r * inv_r;
            let inv_r3 = inv_r2 * inv_r;
            let dipole = dot3(&d, &node.a) * inv_r3;
            let tr_q = node.q[0][0] + node.q[1][1] + node.q[2][2];
            let mut dqd = 0.0;
            for j in 0..3 {
                dqd += d[j] * dot3(&node.q[j], &d);
            }
            let quad = (tr_q - 3.0 * dqd * inv_r2) * inv_r3;
            return Some((dipole + quad) / (4.0 * std::f64::consts::PI));
        }
        if let Some([left, right]) = node.child {
            let wl = self.evaluate_node(left, x)?;
            let wr = self.evaluate_node(right, x)?;
            return Some(wl + wr);
        }
        let mut sum = 0.0;
        for &t in &self.index[node.range.clone()] {
            let w = triangle_winding(x, &self.tris[t]);
            if w >= 1.0 {
                return None;
            }
            sum += w;
        }
        Some(sum)
    }
}

/// mjCFlex::ComputeCellEmpty: which cells of the grid over 'minmax' hold
/// none of the mesh, and the FCM multipliers of those it cuts.
pub fn compute(
    vpos: &[V3],
    elems: &[usize],
    fdim: usize,
    minmax: &[f64; 6],
    cellcount: [usize; 3],
    spec_order: usize,
) -> Fcm {
    let [cx, cy, cz] = cellcount;
    let ncells = cx * cy * cz;
    let mut out = Fcm::default();
    if ncells == 0 {
        return out;
    }
    let dx = minmax[3] - minmax[0];
    let dy = minmax[4] - minmax[1];
    let dz = minmax[5] - minmax[2];
    out.empty = vec![false; ncells];
    out.full = vec![true; ncells];
    out.vol = vec![1.0; ncells];
    out.alphas = vec![Vec::new(); ncells];
    let nvpe = fdim + 1;
    let ne = elems.len() / nvpe;
    if ne == 0 {
        return out;
    }
    let cell_idx_lo = |coord: f64, lo: f64, d: f64, nc: usize| -> usize {
        if d <= 0.0 {
            return 0;
        }
        let eps = 1e-9 * d;
        let c = ((coord - eps - lo) / d * nc as f64).floor() as i64;
        c.min(nc as i64 - 1).max(0) as usize
    };
    let cell_idx_hi = |coord: f64, lo: f64, d: f64, nc: usize| -> usize {
        if d <= 0.0 {
            return 0;
        }
        let eps = 1e-9 * d;
        let c = ((coord + eps - lo) / d * nc as f64).floor() as i64;
        c.min(nc as i64 - 1).max(0) as usize
    };
    let cell_range = |elo: &V3, ehi: &V3| -> ([usize; 3], [usize; 3]) {
        (
            [
                cell_idx_lo(elo[0], minmax[0], dx, cx),
                cell_idx_lo(elo[1], minmax[1], dy, cy),
                cell_idx_lo(elo[2], minmax[2], dz, cz),
            ],
            [
                cell_idx_hi(ehi[0], minmax[0], dx, cx),
                cell_idx_hi(ehi[1], minmax[1], dy, cy),
                cell_idx_hi(ehi[2], minmax[2], dz, cz),
            ],
        )
    };
    // a degenerate box: cells by the elements' boxes only
    if dx <= MINVAL || dy <= MINVAL || dz <= MINVAL {
        let mut has_element = vec![false; ncells];
        for e in 0..ne {
            let (mut elo, mut ehi) = ([1e30; 3], [-1e30; 3]);
            for v in 0..nvpe {
                let vid = elems[nvpe * e + v];
                for j in 0..3 {
                    elo[j] = f64::min(elo[j], vpos[vid][j]);
                    ehi[j] = f64::max(ehi[j], vpos[vid][j]);
                }
            }
            let (c0, c1) = cell_range(&elo, &ehi);
            for ci in c0[0]..=c1[0] {
                for cj in c0[1]..=c1[1] {
                    for ck in c0[2]..=c1[2] {
                        has_element[ci * cy * cz + cj * cz + ck] = true;
                    }
                }
            }
        }
        if ncells > 1 {
            for c in 0..ncells {
                out.empty[c] = !has_element[c];
                out.full[c] = has_element[c];
                out.vol[c] = if has_element[c] { 1.0 } else { 0.0 };
            }
        }
        return out;
    }
    let hx = dx / cx as f64;
    let hy = dy / cy as f64;
    let hz = dz / cz as f64;
    let mx = if cx > 1 { SLIVER_MARGIN * hx } else { 0.0 };
    let my = if cy > 1 { SLIVER_MARGIN * hy } else { 0.0 };
    let mz = if cz > 1 { SLIVER_MARGIN * hz } else { 0.0 };
    let order = spec_order.max(1);
    let nbasis = order + 1;
    let nq_axis = FCM_SUBDIV * nbasis;
    let nq_cell = nq_axis * nq_axis * nq_axis;
    let nmom = 2 * order + 1;
    let (qpts, qwts) = composite_gauss_legendre(order);
    let h = legendre_moment_projector(order, &qpts, &qwts);
    let n_duffy = if order == 1 { 5 } else { 8 };
    let n_duffy_cap = 2 * order + 1;
    let mut duffy = Duffy {
        pts: vec![0.0; n_duffy],
        wts: vec![0.0; n_duffy],
        cap_pts: vec![0.0; n_duffy_cap],
        cap_wts: vec![0.0; n_duffy_cap],
    };
    gauss_legendre(&mut duffy.pts, &mut duffy.wts, n_duffy, 0.0, 1.0);
    gauss_legendre(
        &mut duffy.cap_pts,
        &mut duffy.cap_wts,
        n_duffy_cap,
        0.0,
        1.0,
    );
    let inv_hx = 1.0 / hx;
    let inv_hy = 1.0 / hy;
    let inv_hz = 1.0 / hz;

    // moments_to_cell_quad
    let moments_to_cell_quad = |m: &Moments, c: usize, out: &mut Fcm| {
        let vol_exact = m[0][0][0];
        out.empty[c] = false;
        if vol_exact >= 1.0 - 1e-7 {
            out.full[c] = true;
            out.vol[c] = 1.0;
            out.alphas[c].clear();
        } else if vol_exact <= 1e-12 {
            out.full[c] = false;
            out.vol[c] = FCM_ALPHA_MIN;
            out.alphas[c] = vec![FCM_ALPHA_MIN; nq_cell];
        } else {
            let mut t1 = [[[0.0; 6]; 5]; 5];
            for a in 0..nmom {
                for b in 0..nmom {
                    for pu in 0..nq_axis {
                        let mut s = 0.0;
                        for mc in 0..nmom {
                            s += m[a][b][mc] * h[pu][mc];
                        }
                        t1[a][b][pu] = s;
                    }
                }
            }
            let mut t2 = [[[0.0; 6]; 6]; 5];
            for a in 0..nmom {
                for pt in 0..nq_axis {
                    for pu in 0..nq_axis {
                        let mut s = 0.0;
                        for mb in 0..nmom {
                            s += t1[a][mb][pu] * h[pt][mb];
                        }
                        t2[a][pt][pu] = s;
                    }
                }
            }
            let mut alphas = Vec::with_capacity(nq_cell);
            for ps in 0..nq_axis {
                for pt in 0..nq_axis {
                    for pu in 0..nq_axis {
                        let mut s = 0.0;
                        for ma in 0..nmom {
                            s += t2[ma][pt][pu] * h[ps][ma];
                        }
                        alphas.push(FCM_ALPHA_MIN + (1.0 - FCM_ALPHA_MIN) * s);
                    }
                }
            }
            out.full[c] = false;
            out.vol[c] = FCM_ALPHA_MIN + (1.0 - FCM_ALPHA_MIN) * vol_exact.min(1.0);
            out.alphas[c] = alphas;
        }
    };

    let mut has_element = vec![false; ncells];
    let mut has_core = vec![false; ncells];

    // rasterize_bbox: the cells an element's box covers that it meets, and
    // whether it also meets their shrunken cores
    let rasterize_bbox = |elo: &V3,
                          ehi: &V3,
                          intersects: &dyn Fn(&V3, &V3) -> bool,
                          has_element: &mut Vec<bool>,
                          has_core: &mut Vec<bool>,
                          on_hit: &mut dyn FnMut(usize)| {
        let (c0, c1) = cell_range(elo, ehi);
        for ci in c0[0]..=c1[0] {
            let bmin_x = minmax[0] + ci as f64 * hx;
            let bmax_x = bmin_x + hx;
            for cj in c0[1]..=c1[1] {
                let bmin_y = minmax[1] + cj as f64 * hy;
                let bmax_y = bmin_y + hy;
                for ck in c0[2]..=c1[2] {
                    let bmin_z = minmax[2] + ck as f64 * hz;
                    let bmax_z = bmin_z + hz;
                    let bmin = [bmin_x, bmin_y, bmin_z];
                    let bmax = [bmax_x, bmax_y, bmax_z];
                    if intersects(&bmin, &bmax) {
                        let c = ci * cy * cz + cj * cz + ck;
                        has_element[c] = true;
                        let cmin = [bmin_x + mx, bmin_y + my, bmin_z + mz];
                        let cmax = [bmax_x - mx, bmax_y - my, bmax_z - mz];
                        if intersects(&cmin, &cmax) {
                            has_core[c] = true;
                        }
                        on_hit(c);
                    }
                }
            }
        }
    };
    // finalize_binary_occupancy
    let finalize_binary_occupancy =
        |any_core: bool, has_element: &[bool], has_core: &[bool], out: &mut Fcm| {
            for c in 0..ncells {
                let active = if any_core {
                    has_core[c]
                } else {
                    has_element[c]
                };
                let empty = ncells > 1 && !active;
                out.empty[c] = empty;
                out.full[c] = !empty;
                out.vol[c] = if empty { 0.0 } else { 1.0 };
                out.alphas[c].clear();
            }
        };

    // integrate_tet_collection
    let mut integrate_tet_collection = |tet_verts: &dyn Fn(usize) -> [V3; 4], out: &mut Fcm| {
        let mut valid_tets: Vec<Tet> = Vec::new();
        let mut cell_tets: Vec<Vec<usize>> = vec![Vec::new(); ncells];
        let vol_scale = hx * hy * hz;
        let bbox_eps = 1e-7 * hx.max(hy).max(hz);
        for e in 0..ne {
            let tv = tet_verts(e);
            let (v0, v1, v2, v3) = (&tv[0], &tv[1], &tv[2], &tv[3]);
            let (mut elo, mut ehi) = ([0.0; 3], [0.0; 3]);
            for j in 0..3 {
                elo[j] = v0[j].min(v1[j]).min(v2[j]).min(v3[j]);
                ehi[j] = v0[j].max(v1[j]).max(v2[j]).max(v3[j]);
            }
            let d1 = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
            let d2 = [v2[0] - v0[0], v2[1] - v0[1], v2[2] - v0[2]];
            let d3 = [v3[0] - v0[0], v3[1] - v0[1], v3[2] - v0[2]];
            let c1 = crossvec(&d2, &d3);
            let c2 = crossvec(&d3, &d1);
            let c3 = crossvec(&d1, &d2);
            let det = dot3(&d1, &c1);
            let mut tet_id = None;
            if det.abs() > 1e-14 * vol_scale {
                let mut td = Tet {
                    v: [
                        *v0,
                        if det > 0.0 { *v1 } else { *v2 },
                        if det > 0.0 { *v2 } else { *v1 },
                        *v3,
                    ],
                    v0: *v0,
                    inv_m: [[0.0; 3]; 3],
                    lo: [0.0; 3],
                    hi: [0.0; 3],
                    boundary_mask: 0xF,
                };
                let inv_det = 1.0 / det;
                for j in 0..3 {
                    td.inv_m[0][j] = c1[j] * inv_det;
                    td.inv_m[1][j] = c2[j] * inv_det;
                    td.inv_m[2][j] = c3[j] * inv_det;
                    td.lo[j] = elo[j] - bbox_eps;
                    td.hi[j] = ehi[j] + bbox_eps;
                }
                tet_id = Some(valid_tets.len());
                valid_tets.push(td);
            }
            let tet_ref = tet_id.map(|t| &valid_tets[t]);
            rasterize_bbox(
                &elo,
                &ehi,
                &|bmin: &V3, bmax: &V3| tet_intersects_box([v0, v1, v2, v3], tet_ref, bmin, bmax),
                &mut has_element,
                &mut has_core,
                &mut |c: usize| {
                    if let Some(t) = tet_id {
                        cell_tets[c].push(t);
                    }
                },
            );
        }
        let any_core = has_core.iter().any(|&c| c);
        if valid_tets.is_empty() {
            finalize_binary_occupancy(any_core, &has_element, &has_core, out);
            return;
        }
        // interior faces shared by two tetrahedra with opposite orientation cancel
        let max_ext = dx.max(dy).max(dz).max(1e-6);
        let inv_tol = 1e9 / max_ext;
        let mut welded: std::collections::HashMap<[i64; 3], usize> =
            std::collections::HashMap::new();
        let mut weld = |p: &V3| -> usize {
            let q = [
                llround((p[0] - minmax[0]) * inv_tol),
                llround((p[1] - minmax[1]) * inv_tol),
                llround((p[2] - minmax[2]) * inv_tol),
            ];
            let next = welded.len();
            *welded.entry(q).or_insert(next)
        };
        const TET_FACES: [[usize; 3]; 4] = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        // count, sign_sum, (tid0, f0), (tid1, f1)
        let mut face_map: std::collections::HashMap<
            [usize; 3],
            (i32, i32, (usize, usize), (usize, usize)),
        > = std::collections::HashMap::new();
        for tid in 0..valid_tets.len() {
            let td = &valid_tets[tid];
            let w = [
                weld(&td.v[0]),
                weld(&td.v[1]),
                weld(&td.v[2]),
                weld(&td.v[3]),
            ];
            for (f, tf) in TET_FACES.iter().enumerate() {
                let (mut s0, mut s1, mut s2, mut sign) = (w[tf[0]], w[tf[1]], w[tf[2]], 1);
                if s0 > s1 {
                    std::mem::swap(&mut s0, &mut s1);
                    sign = -sign;
                }
                if s1 > s2 {
                    std::mem::swap(&mut s1, &mut s2);
                    sign = -sign;
                }
                if s0 > s1 {
                    std::mem::swap(&mut s0, &mut s1);
                    sign = -sign;
                }
                let entry = face_map
                    .entry([s0, s1, s2])
                    .or_insert((0, 0, (0, 0), (0, 0)));
                if entry.0 == 0 {
                    entry.2 = (tid, f);
                } else if entry.0 == 1 {
                    entry.3 = (tid, f);
                }
                entry.0 += 1;
                entry.1 += sign;
            }
        }
        for entry in face_map.values() {
            if entry.0 == 2 && entry.1 == 0 {
                valid_tets[entry.2 .0].boundary_mask &= !(1 << entry.2 .1);
                valid_tets[entry.3 .0].boundary_mask &= !(1 << entry.3 .1);
            }
        }
        for ci in 0..cx {
            let bmin_x = minmax[0] + ci as f64 * hx;
            for cj in 0..cy {
                let bmin_y = minmax[1] + cj as f64 * hy;
                for ck in 0..cz {
                    let bmin_z = minmax[2] + ck as f64 * hz;
                    let c = ci * cy * cz + cj * cz + ck;
                    let active = if any_core {
                        has_core[c]
                    } else {
                        has_element[c]
                    };
                    if !active {
                        if ncells > 1 {
                            out.empty[c] = true;
                            out.full[c] = false;
                            out.vol[c] = 0.0;
                        } else {
                            out.empty[c] = false;
                            out.full[c] = false;
                            out.vol[c] = FCM_ALPHA_MIN;
                            out.alphas[c] = vec![FCM_ALPHA_MIN; nq_cell];
                        }
                        continue;
                    }
                    let tets_c = &cell_tets[c];
                    let bmin = [bmin_x, bmin_y, bmin_z];
                    let bmax = [bmin_x + hx, bmin_y + hy, bmin_z + hz];
                    let mut has_boundary_face = false;
                    'tets: for &tid in tets_c {
                        let td = &valid_tets[tid];
                        if td.boundary_mask == 0 {
                            continue;
                        }
                        for (f, tf) in TET_FACES.iter().enumerate() {
                            if td.boundary_mask & (1 << f) == 0 {
                                continue;
                            }
                            if triangle_intersects_box(
                                &td.v[tf[0]],
                                &td.v[tf[1]],
                                &td.v[tf[2]],
                                &bmin,
                                &bmax,
                            ) {
                                has_boundary_face = true;
                                break 'tets;
                            }
                        }
                    }
                    if !has_boundary_face {
                        out.empty[c] = false;
                        out.full[c] = true;
                        out.vol[c] = 1.0;
                        out.alphas[c].clear();
                        continue;
                    }
                    let mut m: Moments = [[[0.0; 5]; 5]; 5];
                    for &tid in tets_c {
                        let td = &valid_tets[tid];
                        let mut lv = [[0.0; 3]; 4];
                        for k in 0..4 {
                            lv[k][0] = (td.v[k][0] - bmin_x) * inv_hx;
                            lv[k][1] = (td.v[k][1] - bmin_y) * inv_hy;
                            lv[k][2] = (td.v[k][2] - bmin_z) * inv_hz;
                        }
                        accumulate_clipped_tet_moments(
                            &lv,
                            td.boundary_mask,
                            1.0,
                            nmom,
                            &duffy,
                            &mut m,
                        );
                    }
                    moments_to_cell_quad(&m, c, out);
                }
            }
        }
    };

    if fdim == 3 {
        integrate_tet_collection(
            &|e: usize| {
                [
                    vpos[elems[4 * e]],
                    vpos[elems[4 * e + 1]],
                    vpos[elems[4 * e + 2]],
                    vpos[elems[4 * e + 3]],
                ]
            },
            &mut out,
        );
    } else if fdim == 2 {
        let origin = [
            0.5 * (minmax[0] + minmax[3]),
            0.5 * (minmax[1] + minmax[4]),
            0.5 * (minmax[2] + minmax[5]),
        ];
        let vol_scale = hx * hy * hz;
        let mut total_det = 0.0;
        let (mut has_pos, mut has_neg) = (false, false);
        let mut is_closed = is_closed_surface_mesh(vpos, elems, ne, minmax);
        if is_closed {
            for e in 0..ne {
                let (a, b, c) = (
                    &vpos[elems[3 * e]],
                    &vpos[elems[3 * e + 1]],
                    &vpos[elems[3 * e + 2]],
                );
                let d1 = [a[0] - origin[0], a[1] - origin[1], a[2] - origin[2]];
                let d2 = [b[0] - origin[0], b[1] - origin[1], b[2] - origin[2]];
                let d3 = [c[0] - origin[0], c[1] - origin[1], c[2] - origin[2]];
                let c1 = crossvec(&d2, &d3);
                let det = dot3(&d1, &c1);
                total_det += det;
                if det > 1e-14 * vol_scale {
                    has_pos = true;
                }
                if det < -1e-14 * vol_scale {
                    has_neg = true;
                }
            }
            if total_det.abs() <= 1e-12 * vol_scale {
                is_closed = false;
            }
        }
        // a closed surface star-shaped about the box's centre: the cones
        // from the centre partition its interior
        if is_closed && !(has_pos && has_neg) {
            integrate_tet_collection(
                &|e: usize| {
                    [
                        origin,
                        vpos[elems[3 * e]],
                        vpos[elems[3 * e + 1]],
                        vpos[elems[3 * e + 2]],
                    ]
                },
                &mut out,
            );
            return out;
        }

        let tris: Vec<Tri> = (0..ne)
            .map(|e| [0, 1, 2].map(|k| vpos[elems[3 * e + k]]))
            .collect();
        let mut cell_tris: Vec<Vec<usize>> = vec![Vec::new(); ncells];
        for (e, [v0, v1, v2]) in tris.iter().enumerate() {
            let (mut elo, mut ehi) = ([0.0; 3], [0.0; 3]);
            for j in 0..3 {
                elo[j] = min3(v0[j], v1[j], v2[j]);
                ehi[j] = max3(v0[j], v1[j], v2[j]);
            }
            rasterize_bbox(
                &elo,
                &ehi,
                &|bmin: &V3, bmax: &V3| triangle_intersects_box(v0, v1, v2, bmin, bmax),
                &mut has_element,
                &mut has_core,
                &mut |c: usize| cell_tris[c].push(e),
            );
        }
        let winding = WindingBvh::build(&tris);
        let inside_at = |x: &V3| winding.evaluate(x).abs() >= 0.5 - 1e-5;

        // Cells the surface crosses are active, of an open sheet too. The
        // winding number is worked out once per run of cells it does not
        // cross, which keeps a closed shell's hollow inside, and on cells
        // it only grazes.
        let mut any_inside = is_closed;
        let mut is_cut_cell = vec![false; ncells];
        for ci in 0..cx {
            let bmin_x = minmax[0] + ci as f64 * hx;
            for cj in 0..cy {
                let bmin_y = minmax[1] + cj as f64 * hy;
                for ck in 0..cz {
                    let bmin_z = minmax[2] + ck as f64 * hz;
                    let c = ci * cy * cz + cj * cz + ck;
                    if !has_element[c] || (!has_core[c] && ncells > 1) {
                        let inside = if !has_element[c] && ck > 0 && !has_element[c - 1] {
                            out.full[c - 1]
                        } else if !has_element[c] && cj > 0 && !has_element[c - cz] {
                            out.full[c - cz]
                        } else if !has_element[c] && ci > 0 && !has_element[c - cy * cz] {
                            out.full[c - cy * cz]
                        } else {
                            inside_at(&[bmin_x + 0.5 * hx, bmin_y + 0.5 * hy, bmin_z + 0.5 * hz])
                        };
                        if !has_element[c] {
                            if inside {
                                any_inside = true;
                                out.empty[c] = false;
                                out.full[c] = true;
                                out.vol[c] = 1.0;
                            } else {
                                out.empty[c] = ncells > 1;
                                out.full[c] = false;
                                out.vol[c] = if ncells > 1 { 0.0 } else { FCM_ALPHA_MIN };
                                if ncells == 1 {
                                    out.alphas[c] = vec![FCM_ALPHA_MIN; nq_cell];
                                }
                            }
                            continue;
                        } else if !inside {
                            out.empty[c] = true;
                            out.full[c] = false;
                            out.vol[c] = 0.0;
                            continue;
                        }
                    }
                    if is_closed {
                        is_cut_cell[c] = true;
                        continue;
                    }

                    // An open surface has no boundary to integrate over:
                    // each Gauss point is in or out by the winding number,
                    // asked once for a panel no triangle crosses.
                    let mut sub_cut = [[[false; FCM_SUBDIV]; FCM_SUBDIV]; FCM_SUBDIV];
                    let mut sub_in = [[[false; FCM_SUBDIV]; FCM_SUBDIV]; FCM_SUBDIV];
                    let n = FCM_SUBDIV as f64;
                    for si in 0..FCM_SUBDIV {
                        let smin_x = bmin_x + (si as f64 * hx) / n;
                        let smax_x = bmin_x + ((si + 1) as f64 * hx) / n;
                        for sj in 0..FCM_SUBDIV {
                            let smin_y = bmin_y + (sj as f64 * hy) / n;
                            let smax_y = bmin_y + ((sj + 1) as f64 * hy) / n;
                            for sk in 0..FCM_SUBDIV {
                                let smin = [smin_x, smin_y, bmin_z + (sk as f64 * hz) / n];
                                let smax = [smax_x, smax_y, bmin_z + ((sk + 1) as f64 * hz) / n];
                                let cut = cell_tris[c].iter().any(|&t| {
                                    triangle_intersects_box(
                                        &tris[t][0],
                                        &tris[t][1],
                                        &tris[t][2],
                                        &smin,
                                        &smax,
                                    )
                                });
                                sub_cut[si][sj][sk] = cut;
                                if !cut {
                                    sub_in[si][sj][sk] = inside_at(&[
                                        0.5 * (smin[0] + smax[0]),
                                        0.5 * (smin[1] + smax[1]),
                                        0.5 * (smin[2] + smax[2]),
                                    ]);
                                }
                            }
                        }
                    }
                    let mut alphas = vec![FCM_ALPHA_MIN; nq_cell];
                    let (mut n_inside, mut vol, mut q) = (0, 0.0, 0);
                    for ps in 0..nq_axis {
                        let x_coord = bmin_x + qpts[ps] * hx;
                        let ws = qwts[ps];
                        for pt in 0..nq_axis {
                            let y_coord = bmin_y + qpts[pt] * hy;
                            let wst = ws * qwts[pt];
                            for pu in 0..nq_axis {
                                let (si, sj, sk) = (ps / nbasis, pt / nbasis, pu / nbasis);
                                let w_q = wst * qwts[pu];
                                let inside = if !sub_cut[si][sj][sk] {
                                    sub_in[si][sj][sk]
                                } else {
                                    inside_at(&[x_coord, y_coord, bmin_z + qpts[pu] * hz])
                                };
                                if inside {
                                    alphas[q] = 1.0;
                                    n_inside += 1;
                                    any_inside = true;
                                }
                                vol += w_q * alphas[q];
                                q += 1;
                            }
                        }
                    }
                    out.empty[c] = false;
                    if n_inside == nq_cell {
                        out.full[c] = true;
                        out.vol[c] = 1.0;
                    } else {
                        out.full[c] = false;
                        out.vol[c] = vol;
                        out.alphas[c] = alphas;
                    }
                }
            }
        }

        // A closed surface: the signed cones from the box's centre, their
        // moments summed in the cells it cuts.
        if is_closed {
            let mut cell_moments: Vec<Moments> = vec![[[[0.0; 5]; 5]; 5]; ncells];
            let orient = if total_det >= 0.0 { 1.0 } else { -1.0 };
            for [a, b, c] in &tris {
                let d1 = [a[0] - origin[0], a[1] - origin[1], a[2] - origin[2]];
                let d2 = [b[0] - origin[0], b[1] - origin[1], b[2] - origin[2]];
                let d3 = [c[0] - origin[0], c[1] - origin[1], c[2] - origin[2]];
                let det = dot3(&d1, &crossvec(&d2, &d3));
                // (a flat cone keeps the triangle's own orientation: its
                // face still carries flux)
                let positive = det > 0.0 || det.abs() <= 1e-14 * vol_scale;
                let sign_w = if positive { orient } else { -orient };
                let tv = [
                    &origin,
                    if positive { a } else { b },
                    if positive { b } else { a },
                    c,
                ];
                let (mut elo, mut ehi) = ([0.0; 3], [0.0; 3]);
                for j in 0..3 {
                    elo[j] = min3(origin[j], a[j], b[j]).min(c[j]);
                    ehi[j] = max3(origin[j], a[j], b[j]).max(c[j]);
                }
                let (c_lo, c_hi) = cell_range(&elo, &ehi);
                for ci in c_lo[0]..=c_hi[0] {
                    let bmin_x = minmax[0] + ci as f64 * hx;
                    for cj in c_lo[1]..=c_hi[1] {
                        let bmin_y = minmax[1] + cj as f64 * hy;
                        for ck in c_lo[2]..=c_hi[2] {
                            let cell = ci * cy * cz + cj * cz + ck;
                            if !is_cut_cell[cell] {
                                continue;
                            }
                            let bmin_z = minmax[2] + ck as f64 * hz;
                            let lv = tv.map(|p| {
                                [
                                    (p[0] - bmin_x) * inv_hx,
                                    (p[1] - bmin_y) * inv_hy,
                                    (p[2] - bmin_z) * inv_hz,
                                ]
                            });
                            accumulate_clipped_tet_moments(
                                &lv,
                                0x8,
                                sign_w,
                                nmom,
                                &duffy,
                                &mut cell_moments[cell],
                            );
                        }
                    }
                }
            }
            for c in 0..ncells {
                if is_cut_cell[c] {
                    moments_to_cell_quad(&cell_moments[c], c, &mut out);
                }
            }
        }

        // An open surface that encloses nothing fills the cells it meets.
        if !any_inside {
            let any_core = has_core.iter().any(|&c| c);
            finalize_binary_occupancy(any_core, &has_element, &has_core, &mut out);
        }
    } else {
        for e in 0..ne {
            let (v0, v1) = (&vpos[elems[2 * e]], &vpos[elems[2 * e + 1]]);
            let (mut elo, mut ehi) = ([0.0; 3], [0.0; 3]);
            for j in 0..3 {
                elo[j] = v0[j].min(v1[j]);
                ehi[j] = v0[j].max(v1[j]);
            }
            // SegmentIntersectsBox
            rasterize_bbox(
                &elo,
                &ehi,
                &|bmin: &V3, bmax: &V3| triangle_intersects_box(v0, v1, v1, bmin, bmax),
                &mut has_element,
                &mut has_core,
                &mut |_c: usize| {},
            );
        }
        let any_core = has_core.iter().any(|&c| c);
        finalize_binary_occupancy(any_core, &has_element, &has_core, &mut out);
    }
    out
}

/// NodeCellRange: the cells along one axis that touch grid node g.
pub fn node_cell_range(g: usize, order: usize, nc: usize) -> (usize, usize) {
    (
        if g == 0 { 0 } else { (g - 1) / order },
        (nc - 1).min(g / order),
    )
}

/// MassBasis1D: the positive mass-lumping basis on [0, 1].
fn mass_basis_1d(s: f64, l: usize, order: usize) -> f64 {
    if order == 1 {
        return if l == 0 { 1.0 - s } else { s };
    }
    if l == 0 {
        return 0.5 * (1.0 - s) * (1.0 - s);
    }
    if l == 1 {
        return 0.5 + s * (1.0 - s);
    }
    0.5 * s * s
}

/// mjCFlex::NodeMassWeight: the FCM volume-weighted mass weight of node
/// (gi, gj, gk).
pub fn node_mass_weight(fcm: &Fcm, cellcount: [usize; 3], spec_order: usize, g: [usize; 3]) -> f64 {
    let [cx, cy, cz] = cellcount;
    let order = spec_order.max(1);
    let nbasis = order + 1;
    let nq_axis = FCM_SUBDIV * nbasis;
    let (qpts, qwts) = composite_gauss_legendre(order);
    let mut m1d = [[0.0; 6]; 3];
    for l in 0..nbasis {
        for p in 0..nq_axis {
            m1d[l][p] = qwts[p] * mass_basis_1d(qpts[p], l, order);
        }
    }
    let mass_p1 = [0.5, 0.5, 0.0];
    let mass_p2 = [1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0];
    let full_w = if order == 1 { mass_p1 } else { mass_p2 };
    let (ci_min, ci_max) = node_cell_range(g[0], order, cx);
    let (cj_min, cj_max) = node_cell_range(g[1], order, cy);
    let (ck_min, ck_max) = node_cell_range(g[2], order, cz);
    let mut weight = 0.0;
    for ci in ci_min..=ci_max {
        for cj in cj_min..=cj_max {
            for ck in ck_min..=ck_max {
                let c = ci * cy * cz + cj * cz + ck;
                if !fcm.empty.is_empty() && fcm.empty[c] {
                    continue;
                }
                let li = g[0] - ci * order;
                let lj = g[1] - cj * order;
                let lk = g[2] - ck * order;
                let w_full = full_w[li] * full_w[lj] * full_w[lk];
                if c >= fcm.alphas.len() || fcm.alphas[c].is_empty() {
                    weight += w_full;
                } else {
                    let alphas = &fcm.alphas[c];
                    let (ms, mt, mu) = (&m1d[li], &m1d[lj], &m1d[lk]);
                    let mut c_weight = 0.0;
                    let mut q_idx = 0;
                    for ps in 0..nq_axis {
                        let ws = ms[ps];
                        for pt in 0..nq_axis {
                            let wst = ws * mt[pt];
                            for pu in 0..nq_axis {
                                c_weight += wst * mu[pu] * alphas[q_idx];
                                q_idx += 1;
                            }
                        }
                    }
                    weight += c_weight.max(FCM_MASS_MIN * w_full);
                }
            }
        }
    }
    weight
}

/// ComputeCellEmpty behind MuJoCo's cache: the first result worked out
/// for a signature serves every later call with the same one.
pub fn cached(
    cache: &mut Cache,
    vpos: &[V3],
    elems: &[usize],
    fdim: usize,
    minmax: &[f64; 6],
    cellcount: [usize; 3],
    spec_order: usize,
) -> Fcm {
    let ncells = cellcount[0] * cellcount[1] * cellcount[2];
    let ne = elems.len() / (fdim + 1);
    let degenerate = minmax[3] - minmax[0] <= MINVAL
        || minmax[4] - minmax[1] <= MINVAL
        || minmax[5] - minmax[2] <= MINVAL;
    // (the cache is consulted only past the early returns)
    let s = if ncells == 0 || ne == 0 || degenerate {
        None
    } else {
        sig(vpos, elems, fdim, spec_order, cellcount, minmax)
    };
    if let Some(s) = &s {
        if let Some((_, f)) = cache.iter().find(|(k, _)| k == s) {
            return f.clone();
        }
    }
    let f = compute(vpos, elems, fdim, minmax, cellcount, spec_order);
    if let Some(s) = s {
        cache.push((s, f.clone()));
    }
    f
}
