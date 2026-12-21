//! Continuous collision of flexes (`engine_collision_continuous.c`): the
//! distances of vertices, edges and static geoms' features, the broad phase
//! that gathers every pair a sweep can bring into contact, and conservative
//! advancement, which bounds a step so that no pair passes through another.
//! Gaps are measured from the flexes' midsurfaces.

use super::collision::tri_weights;
use super::collision_flex::seg_weights;
use super::gjk;
use super::math::*;
use super::model::*;
use super::Data;

const INF: f64 = 1e30;

/// What a pair is of (`mjcFlexPairType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PairType {
    VertTri,
    EdgeEdge,
    VertGeom,
    CornerTri,
    GeomEdge,
    CornerEdge,
}
use PairType::*;

/// `mjcFlexPair`: its points (or a geom's feature, then points), and the
/// geom, none between flexes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub ty: PairType,
    pub idx: [usize; 4],
    pub g: Option<usize>,
}

impl Pair {
    /// `mjc_pairVerts`: the flex points it involves.
    pub fn verts(&self) -> &[usize] {
        match self.ty {
            VertTri | EdgeEdge => &self.idx[..4],
            VertGeom => &self.idx[..1],
            CornerTri => &self.idx[1..4],
            GeomEdge | CornerEdge => &self.idx[1..3],
        }
    }
}

/// `mjc_PtTri`: the distance from a point to a triangle, the closest
/// point and its weights.
pub fn pt_tri(p: V3, a: V3, b: V3, c: V3) -> (f64, V3, V3) {
    let w = tri_weights(p, a, b, c);
    let mut cp = [0.0; 3];
    for k in 0..3 {
        cp[k] = w[0] * a[k] + w[1] * b[k] + w[2] * c[k];
    }
    let dd = sub(p, cp);
    (dot(dd, dd).sqrt(), cp, w)
}

/// `mjc_SegSeg`: the distance between two segments, the closest points
/// and their parameters.
pub fn seg_seg(p1: V3, p2: V3, q1: V3, q2: V3) -> (f64, V3, V3, [f64; 2]) {
    let (_, w) = seg_weights(p1, p2, q1, q2);
    let (mut c1, mut c2) = ([0.0; 3], [0.0; 3]);
    for k in 0..3 {
        c1[k] = p1[k] + w[0] * (p2[k] - p1[k]);
        c2[k] = q1[k] + w[1] * (q2[k] - q1[k]);
    }
    let dd = sub(c1, c2);
    (dot(dd, dd).sqrt(), c1, c2, [w[0], w[1]])
}

/// `mjc_GeomDist`: the distance from a geom's surface to the point `x`
/// and the normal there, outward; a large distance when the geom has none
/// or it is beyond `distmax`.
pub fn geom_dist(m: &Model, d: &Data, g: usize, x: V3, distmax: f64) -> (f64, V3) {
    let geom = &m.geoms[g];
    let (gpos, gmat, size) = (d.geom_xpos[g], &d.geom_xmat[g], geom.size);
    let dx = sub(x, gpos);
    let up = [0.0, 0.0, 1.0];
    if geom.ty == GeomType::Plane {
        let pn = [gmat[2], gmat[5], gmat[8]];
        return (dot(pn, dx), pn);
    }
    if geom.ty == GeomType::Sphere {
        let l = dot(dx, dx).sqrt();
        if l < 1e-12 {
            return (-size[0], up);
        }
        return (l - size[0], scl(dx, 1.0 / l));
    }
    let p = mat_t_vec(gmat, dx);
    let mut nl = [0.0; 3];
    let dist;
    match geom.ty {
        GeomType::Capsule => {
            let hz = size[1];
            let zc = if p[2] > hz {
                hz
            } else if p[2] < -hz {
                -hz
            } else {
                p[2]
            };
            let q = [p[0], p[1], p[2] - zc];
            let l = dot(q, q).sqrt();
            if l < 1e-12 {
                nl[0] = 1.0;
            } else {
                nl = scl(q, 1.0 / l);
            }
            dist = l - size[0];
        }
        GeomType::Box => {
            let mut q = [0.0; 3];
            let mut outside = false;
            for k in 0..3 {
                let c = if p[k] > size[k] {
                    size[k]
                } else if p[k] < -size[k] {
                    -size[k]
                } else {
                    p[k]
                };
                q[k] = p[k] - c;
                outside |= q[k] != 0.0;
            }
            if outside {
                let l = dot(q, q).sqrt();
                dist = l;
                nl = scl(q, 1.0 / l);
            } else {
                // Inside: the face it is least deep under.
                let (mut ax, mut best) = (0, INF);
                for k in 0..3 {
                    let pen = size[k] - if p[k] < 0.0 { -p[k] } else { p[k] };
                    if pen < best {
                        best = pen;
                        ax = k;
                    }
                }
                dist = -best;
                nl[ax] = if p[ax] > 0.0 { 1.0 } else { -1.0 };
            }
        }
        GeomType::Mesh | GeomType::Cylinder | GeomType::Ellipsoid => {
            let mesh = geom.mesh.as_deref();
            if geom.ty == GeomType::Mesh && mesh.is_none_or(|mm| mm.polynormal.is_empty()) {
                return (INF, up);
            }
            let (gdist, near) = gjk::point_distance(
                m.opt.ccd_tolerance,
                m.opt.ccd_iterations,
                x,
                geom,
                gpos,
                *gmat,
                distmax,
            );
            if gdist > distmax {
                return (INF, up);
            }
            if gdist > 0.0 {
                let mut diff = sub(x, near);
                if normalize(&mut diff) > 0.0 {
                    return (gdist, diff);
                }
            }
            // Inside or on the surface.
            if let (GeomType::Mesh, Some(mm)) = (geom.ty, mesh) {
                let mut best = -INF;
                let mut bestn = mm.polynormal[0];
                for (pnl, poly) in mm.polynormal.iter().zip(&mm.polyvert) {
                    let v0 = mm.vert[poly[0]];
                    let c = pnl[0] * v0[0] as f64 + pnl[1] * v0[1] as f64 + pnl[2] * v0[2] as f64;
                    let dd = dot(*pnl, p) - c;
                    if dd > best {
                        best = dd;
                        bestn = *pnl;
                    }
                }
                dist = best;
                nl = bestn;
            } else if geom.ty == GeomType::Cylinder {
                let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
                let pr = size[0] - r;
                let pz = size[1] - p[2].abs();
                if pr < pz {
                    dist = -pr;
                    if r > MINVAL {
                        nl[0] = p[0] / r;
                        nl[1] = p[1] / r;
                    } else {
                        nl[0] = 1.0;
                    }
                } else {
                    dist = -pz;
                    nl[2] = if p[2] >= 0.0 { 1.0 } else { -1.0 };
                }
            } else {
                let q = [p[0] / size[0], p[1] / size[1], p[2] / size[2]];
                let qnorm = norm(q);
                let smin = size[0].min(size[1].min(size[2]));
                dist = (qnorm - 1.0) * smin;
                nl = [
                    p[0] / (size[0] * size[0]),
                    p[1] / (size[1] * size[1]),
                    p[2] / (size[2] * size[2]),
                ];
                if normalize(&mut nl) == 0.0 {
                    nl[0] = 0.0;
                    nl[2] = 1.0;
                }
            }
        }
        GeomType::Sdf => {
            if geom.sdf_plugin.is_none() {
                if geom.mesh.as_ref().is_none_or(|mm| mm.octree.is_none()) {
                    return (INF, up);
                }
                if distmax < INF {
                    let la = super::sdf::geom_aabb(m, g);
                    let mut q2 = 0.0;
                    for k in 0..3 {
                        let dk = (p[k] - la[k]).abs() - la[3 + k];
                        if dk > 0.0 {
                            q2 += dk * dk;
                        }
                    }
                    let dmax = if distmax > 0.0 { distmax } else { 0.0 };
                    if q2 > dmax * dmax {
                        return (INF, up);
                    }
                }
            }
            let Some(dd) = super::sdf::distance(m, g, p) else {
                return (INF, up);
            };
            dist = dd;
            if !dist.is_finite() || dist.abs() > 1e10 || dist > distmax {
                return (INF, up);
            }
            nl = super::sdf::gradient(m, g, p);
            if nl.iter().any(|x| !x.is_finite() || x.abs() > 1e10) || normalize(&mut nl) < MINVAL {
                nl = up;
            }
        }
        _ => return (INF, up),
    }
    (dist, mat_vec(gmat, nl))
}

/// `featRadius`: how far inside its surface a geom's features lie.
fn feat_radius(m: &Model, g: Option<usize>) -> f64 {
    g.map_or(0.0, |g| match m.geoms[g].ty {
        GeomType::Sphere | GeomType::Capsule => m.geoms[g].size[0],
        _ => 0.0,
    })
}

/// `mjc_GeomVerts`: a geom's corners.
fn geom_verts(m: &Model, d: &Data, g: usize) -> Vec<V3> {
    let geom = &m.geoms[g];
    let (pos, mat, size) = (d.geom_xpos[g], &d.geom_xmat[g], geom.size);
    match geom.ty {
        GeomType::Sphere => vec![pos],
        GeomType::Capsule => {
            let wa = mat_vec(mat, [0.0, 0.0, size[1]]);
            vec![sub(pos, wa), add(pos, wa)]
        }
        GeomType::Box => {
            let mut out = Vec::with_capacity(8);
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    for sz in [-1.0, 1.0] {
                        out.push(add(
                            pos,
                            mat_vec(mat, [sx * size[0], sy * size[1], sz * size[2]]),
                        ));
                    }
                }
            }
            out
        }
        GeomType::Mesh => {
            let vert = geom.mesh.as_ref().map_or(&[][..], |mm| &mm.vert);
            vert.iter()
                .map(|v| add(pos, mat_vec(mat, v.map(f64::from))))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// `mjc_GeomEdges`: a geom's edges, a mesh hull's each once.
fn geom_edges(m: &Model, d: &Data, g: usize) -> Vec<[V3; 2]> {
    let geom = &m.geoms[g];
    let (pos, mat, size) = (d.geom_xpos[g], &d.geom_xmat[g], geom.size);
    match geom.ty {
        GeomType::Capsule => {
            let v = geom_verts(m, d, g);
            vec![[v[0], v[1]]]
        }
        GeomType::Box => {
            let mut out = Vec::with_capacity(12);
            for axis in 0..3 {
                let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
                for s1 in [-1.0, 1.0] {
                    for s2 in [-1.0, 1.0] {
                        let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
                        lo[axis] = -size[axis];
                        hi[axis] = size[axis];
                        lo[a1] = s1 * size[a1];
                        hi[a1] = lo[a1];
                        lo[a2] = s2 * size[a2];
                        hi[a2] = lo[a2];
                        out.push([add(pos, mat_vec(mat, lo)), add(pos, mat_vec(mat, hi))]);
                    }
                }
            }
            out
        }
        GeomType::Mesh => {
            let Some(mm) = &geom.mesh else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for poly in &mm.polyvert {
                for (j, &a) in poly.iter().enumerate() {
                    let b = poly[(j + 1) % poly.len()];
                    if a < b {
                        let at = |v: usize| add(pos, mat_vec(mat, mm.vert[v].map(f64::from)));
                        out.push([at(a), at(b)]);
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

/// `mjc_standoff`.
pub fn standoff(band: f64, cap: f64) -> f64 {
    if band < cap {
        band
    } else {
        cap
    }
}

/// `gapNormal`: from `p2` to `p1`; none when they coincide.
fn gap_normal(p1: V3, p2: V3, dd: f64) -> V3 {
    if dd < MINVAL {
        return [0.0; 3];
    }
    [
        (p1[0] - p2[0]) / dd,
        (p1[1] - p2[1]) / dd,
        (p1[2] - p2[2]) / dd,
    ]
}

/// A pair's gap, its normal, and each point's weight in the gap's change
/// (`mjc_pairGap`; the points are [`Pair::verts`]'s).
pub fn pair_gap(
    pair: &Pair,
    m: &Model,
    d: &Data,
    x: &[V3],
    topo: &Topo,
    radii: &[f64],
    cutoff: f64,
) -> (f64, V3, [f64; 4]) {
    let i = pair.idx;
    match pair.ty {
        VertTri => {
            let (dd, cp, w) = pt_tri(x[i[0]], x[i[1]], x[i[2]], x[i[3]]);
            (dd, gap_normal(x[i[0]], cp, dd), [1.0, -w[0], -w[1], -w[2]])
        }
        EdgeEdge => {
            let (dd, c1, c2, st) = seg_seg(x[i[0]], x[i[1]], x[i[2]], x[i[3]]);
            (
                dd,
                gap_normal(c1, c2, dd),
                [1.0 - st[0], st[0], -(1.0 - st[1]), -st[1]],
            )
        }
        VertGeom => {
            let (dd, n) = geom_dist(m, d, pair.g.unwrap(), x[i[0]], cutoff + radii[i[0]]);
            (dd, n, [1.0, 0.0, 0.0, 0.0])
        }
        CornerTri => {
            let corner = topo.gv[i[0]];
            let (dd, cp, w) = pt_tri(corner, x[i[1]], x[i[2]], x[i[3]]);
            let n = gap_normal(corner, cp, dd);
            (dd - feat_radius(m, pair.g), n, [-w[0], -w[1], -w[2], 0.0])
        }
        GeomEdge | CornerEdge => {
            let [p1, p2] = topo.feature(pair);
            let (dd, c1, c2, st) = seg_seg(p1, p2, x[i[1]], x[i[2]]);
            let n = gap_normal(c1, c2, dd);
            (
                dd - feat_radius(m, pair.g),
                n,
                [-(1.0 - st[1]), -st[1], 0.0, 0.0],
            )
        }
    }
}

/// `mjc_pairBand`: the distance at which a pair is seen, no more than
/// its thinnest flex's radius.
pub fn pair_band(pair: &Pair, radii: &[f64], band: f64) -> f64 {
    let v = pair.verts();
    let has_pos = v.iter().any(|&v| radii[v] > 0.0);
    let mut g = band;
    for &v in v {
        if (!has_pos || radii[v] > 0.0) && radii[v] < g {
            g = radii[v];
        }
    }
    g
}

/// `pairBandUpper`: the band of a point of radius `r` against a flex whose
/// largest radius is `rmax_other` (`other_pos` when all its radii are
/// positive; otherwise an all-zero target keeps `r`, as `mjc_pairBand`).
fn pair_band_upper(r: f64, rmax_other: f64, other_pos: bool, band: f64) -> f64 {
    let rb = if r > 0.0 {
        if other_pos {
            r.min(rmax_other)
        } else {
            r
        }
    } else {
        rmax_other
    };
    if rb > 0.0 {
        band.min(rb)
    } else {
        0.0
    }
}

/// `pairBandFlexMax`: an upper bound on the radius `pair_band_upper` sees
/// for a pair of flexes.
fn pair_band_flex_max(pos_k: bool, rmax_k: f64, pos_j: bool, rmax_j: f64) -> f64 {
    match (pos_k, pos_j) {
        (true, true) => rmax_k.min(rmax_j),
        (true, false) => rmax_k,
        (false, true) => rmax_j,
        _ => rmax_k.max(rmax_j),
    }
}

/// `conGapAdv`: a pair's gap with its points moved by `t·dxw`.
fn gap_advanced(con: &Pair, m: &Model, d: &Data, x: &[V3], dxw: &[V3], t: f64, topo: &Topo) -> f64 {
    let mut p = [[0.0; 3]; 4];
    for (p, &v) in p.iter_mut().zip(con.verts()) {
        for k in 0..3 {
            let dk = dxw[v][k];
            p[k] = x[v][k] + if dk != 0.0 { t * dk } else { 0.0 };
        }
    }
    match con.ty {
        VertTri => pt_tri(p[0], p[1], p[2], p[3]).0,
        EdgeEdge => seg_seg(p[0], p[1], p[2], p[3]).0,
        VertGeom => geom_dist(m, d, con.g.unwrap(), p[0], INF).0,
        CornerTri => pt_tri(topo.gv[con.idx[0]], p[0], p[1], p[2]).0 - feat_radius(m, con.g),
        GeomEdge | CornerEdge => {
            let [a, b] = topo.feature(con);
            seg_seg(a, b, p[0], p[1]).0 - feat_radius(m, con.g)
        }
    }
}

/// `mjc_advance`: the part of the move `dxw` that closes no pair's gap
/// by more than four fifths; whether the whole move brings each pair into
/// contact, and the time it does.
#[allow(clippy::too_many_arguments)]
pub fn advance(
    m: &Model,
    d: &Data,
    x: &[V3],
    dxw: &[V3],
    topo: &Topo,
    cand: &[Pair],
    cgap: &[f64],
    pt2flex: &[usize],
) -> (f64, Vec<bool>, Vec<f64>) {
    let nfv = topo.nfv;
    let mut alpha = 1.0;
    let mut appr = vec![false; cand.len()];
    let mut toi = vec![1.0; cand.len()];
    for (c, con) in cand.iter().enumerate() {
        let g0 = cgap[c];
        if g0 <= 0.0 {
            continue;
        }
        let v = con.verts();
        let between = matches!(con.ty, VertTri | EdgeEdge);
        let other = if con.ty == VertTri {
            con.idx[1]
        } else {
            con.idx[2]
        };
        // Within one flex the motion it shares closes nothing.
        let own =
            between && con.idx[0] < nfv && other < nfv && pt2flex[con.idx[0]] == pt2flex[other];
        let mut dp = [[0.0; 3]; 4];
        for (dp, &v) in dp.iter_mut().zip(v) {
            *dp = dxw[v];
        }
        if own {
            let mut mean = [0.0; 3];
            for q in 0..4 {
                for k in 0..3 {
                    mean[k] += dp[q][k];
                }
            }
            for k in 0..3 {
                mean[k] /= 4.0;
            }
            for q in 0..4 {
                for k in 0..3 {
                    dp[q][k] -= mean[k];
                }
            }
        }
        let largest = |r: std::ops::Range<usize>| {
            let mut b2 = 0.0;
            for q in r {
                let s2 = dot(dp[q], dp[q]);
                if s2 > b2 {
                    b2 = s2;
                }
            }
            if b2 > 0.0 {
                b2.sqrt()
            } else {
                0.0
            }
        };
        let mut l = match con.ty {
            VertTri => largest(0..1) + largest(1..4),
            EdgeEdge => largest(0..2) + largest(2..4),
            _ => largest(0..v.len()),
        };
        let is_sdf = con.ty == VertGeom && m.geoms[con.g.unwrap()].ty == GeomType::Sdf;
        if is_sdf {
            l *= 2.0;
        }
        if l < 1e-12 {
            continue;
        }
        if l <= 0.8 * g0
            && (!is_sdf
                || m.geoms[con.g.unwrap()].sdf_plugin.is_none()
                || gap_advanced(con, m, d, x, dxw, 1.0, topo) >= 0.2 * g0)
        {
            continue;
        }
        appr[c] = true;
        let gtarget = 0.2 * g0;
        let (mut t, mut t_safe, mut g_safe) = (0.0, 0.0, g0);
        for it in 0..32 {
            let g = if it == 0 {
                g0
            } else {
                gap_advanced(con, m, d, x, dxw, t, topo)
            };
            if is_sdf && it > 0 && g < gtarget {
                // The field is steeper than taken to be: back to the last
                // time known safe, with a tighter bound.
                let step = t - t_safe;
                if step <= 1e-12 {
                    t = t_safe;
                    break;
                }
                let dg = g_safe - g;
                let l_req = if dg > 0.0 { 2.0 * (dg / step) } else { 2.0 * l };
                l = if l_req > l { l_req } else { 2.0 * l };
                t = t_safe + (g_safe - gtarget) / l;
                continue;
            }
            t_safe = t;
            g_safe = g;
            let room = g - gtarget;
            if room <= 1e-9 * g0 {
                break;
            }
            let dt = room / l;
            if t + dt >= 1.0 {
                if !is_sdf || t >= 1.0 {
                    t = 1.0;
                    break;
                }
                t = 1.0;
                continue;
            }
            t += dt;
        }
        if is_sdf && t != t_safe {
            t = t_safe;
        }
        toi[c] = t;
        if t < alpha {
            alpha = t;
        }
    }
    (alpha, appr, toi)
}

/// `bandOffset`: the radii between the midsurfaces' gap and the skins'.
fn band_offset(con: &Pair, radii: &[f64]) -> f64 {
    match con.ty {
        VertTri => radii[con.idx[0]] + radii[con.idx[1]],
        EdgeEdge => radii[con.idx[0]] + radii[con.idx[2]],
        VertGeom => radii[con.idx[0]],
        _ => radii[con.idx[1]],
    }
}

/// `padEps`.
fn pad_eps(v: f64) -> f64 {
    v + (1e-9 * v.abs() + 1e-12)
}

fn max_abs3(v: &[f64]) -> f64 {
    v[0].abs().max(v[1].abs()).max(v[2].abs())
}

/// `geomBoxEps`.
fn geom_box_eps(scale: f64) -> f64 {
    1e-9 * scale
}

/// `geomBoxReach`: how far from a flex's boxes a geom's feature may be
/// and still matter, and the slack for rounding (none when not a number).
fn geom_box_reach(
    thresh: f64,
    rmax: f64,
    rk: f64,
    ghat: f64,
    sweep: f64,
    stale: f64,
    ra: &[f64; 6],
) -> Option<(f64, f64)> {
    let dr = if rmax > rk { rmax - rk } else { 0.0 };
    let pb = pair_band_upper(rmax, rmax, false, ghat).max(0.0);
    let tg = if thresh < pb || thresh.is_nan() {
        thresh
    } else {
        pb
    };
    let box_g = tg + sweep + stale + dr;
    let scale = 1.0 + tg.abs() + sweep + stale + dr + rk + max_abs3(ra) + max_abs3(&ra[3..]);
    (!scale.is_nan()).then(|| (box_g, geom_box_eps(scale)))
}

/// `pairBand2`.
fn pair_band2(r0: f64, r1: f64, band: f64) -> f64 {
    if r0 == r1 {
        return if r0 < band { r0 } else { band };
    }
    let has_pos = r0 > 0.0 || r1 > 0.0;
    let mut g = band;
    for r in [r0, r1] {
        if (!has_pos || r > 0.0) && r < g {
            g = r;
        }
    }
    g
}

/// `closingBound2`: the largest squared displacement of one side's points
/// against the other's.
fn closing_bound2(idx: &[usize; 4], n1: usize, dfrom: &[V3], dto: &[V3]) -> f64 {
    let dv = idx.map(|v| sub(dto[v], dfrom[v]));
    let mut bound2 = 0.0;
    for a in &dv[..n1] {
        for b in &dv[n1..] {
            let e = sub(*a, *b);
            let l2 = dot(e, e);
            if l2 > bound2 {
                bound2 = l2;
            }
        }
    }
    bound2
}

/// `exceedsSumSq`.
fn exceeds_sum_sq(d2: f64, m0e: f64, bound2: f64) -> bool {
    let m0e2 = m0e * m0e;
    if bound2 == 0.0 {
        return d2 > m0e2;
    }
    let b2e = bound2 * (1.0 + 2e-5) + 1e-24;
    let rem = d2 - m0e2 - b2e;
    rem > 0.0 && rem * rem > 4.0 * m0e2 * b2e * (1.0 + 1e-5)
}

/// `aabbHit`.
fn aabb_hit(na: &[f64; 6], c: &V3, h: &V3) -> bool {
    (na[0] - c[0]).abs() <= na[3] + h[0]
        && (na[1] - c[1]).abs() <= na[4] + h[1]
        && (na[2] - c[2]).abs() <= na[5] + h[2]
}

/// `aabbOverlap`.
fn aabb_overlap(a: &[f64; 6], b: &[f64; 6], pad: f64) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() <= a[3 + k] + b[3 + k] + pad)
}

/// `bvhBox`: the elements whose boxes meet `c ± h`, in the order the
/// descent finds them.
fn bvh_box(m: &Model, d: &Data, f: usize, c: &V3, h: &V3, out: &mut Vec<usize>) {
    out.clear();
    let (bvh, aabb) = (&m.flexes[f].bvh, &d.flex_bvh[f]);
    if aabb.is_empty() || !aabb_hit(&aabb[0], c, h) {
        return;
    }
    if bvh.nodeid[0] >= 0 {
        out.push(bvh.nodeid[0] as usize);
        return;
    }
    let mut stack = vec![0usize];
    while let Some(node) = stack.pop() {
        if bvh.nodeid[node] >= 0 {
            out.push(bvh.nodeid[node] as usize);
            continue;
        }
        let [c0, c1] = bvh.child[node];
        let h0 = c0 >= 0 && aabb_hit(&aabb[c0 as usize], c, h);
        let mut h1 = c1 >= 0 && aabb_hit(&aabb[c1 as usize], c, h);
        // A leaf that the stack would hand back next is taken at once.
        if h1 && bvh.nodeid[c1 as usize] >= 0 {
            out.push(bvh.nodeid[c1 as usize] as usize);
            h1 = false;
        }
        if h0 {
            if bvh.nodeid[c0 as usize] >= 0 && !h1 {
                out.push(bvh.nodeid[c0 as usize] as usize);
            } else {
                stack.push(c0 as usize);
            }
        }
        if h1 {
            stack.push(c1 as usize);
        }
    }
}

/// `ipcFlexSupported`: whether the IPC step resolves the flex's contacts:
/// a cloth's, a lattice solid's, a round rope's.
pub fn owns_flex(m: &Model, f: usize) -> bool {
    let fl = &m.flexes[f];
    if !fl.exact.ipc && !m.opt.ipc {
        return false;
    }
    if fl.order > 0 {
        return fl.dim == 2 || (fl.dim == 3 && !fl.bvh.nodeid.is_empty());
    }
    fl.dim == 2 || (fl.dim == 1 && fl.radius > 0.0 && super::rod::box_size(fl).is_none())
}

/// `ipcGeomSupported`.
fn geom_supported(dim: usize, ty: GeomType) -> bool {
    ty != GeomType::HField
        && !(dim == 1 && matches!(ty, GeomType::Cylinder | GeomType::Ellipsoid | GeomType::Sdf))
}

/// `mjc_ipcOwnsFlexFlex`: whether the two flexes' contact is the IPC
/// step's.
pub fn owns_flex_flex(m: &Model, f1: usize, f2: usize) -> bool {
    owns_flex(m, f1) && owns_flex(m, f2)
}

/// `mjc_ipcOwnsFlexGeom`: whether the flex's contact with the geom is.
pub fn owns_flex_geom(m: &Model, f: usize, g: usize) -> bool {
    owns_flex(m, f)
        && m.bodies[m.geoms[g].body].weldid == 0
        && geom_supported(m.flexes[f].dim, m.geoms[g].ty)
}

fn mask_filtered(t1: u32, a1: u32, t2: u32, a2: u32) -> bool {
    t1 & a2 == 0 && t2 & a1 == 0
}

/// A flex's surface: triangles, edges, each triangle's edges, and a solid's
/// surface triangles by element.
#[derive(Default)]
struct Surf {
    dim3: bool,
    built: bool,
    rad_unif: bool,
    /// Every vertex has a positive radius (`rad_pos`).
    rad_pos: bool,
    tri: Vec<[usize; 3]>,
    edge: Vec<[usize; 2]>,
    /// Three a triangle, one a segment.
    triedge: Vec<Vec<usize>>,
    tet_tri: Vec<Vec<usize>>,
}

/// `buildDim3Surf`.
fn build_dim3(f: &super::flex::Flex) -> Surf {
    let sorted = |mut t: [usize; 3]| {
        t.sort_unstable();
        t
    };
    let shell = &f.shell_tri;
    let faces: std::collections::HashMap<[usize; 3], usize> = shell
        .iter()
        .enumerate()
        .map(|(s, t)| (sorted(*t), s))
        .collect();
    let mut tet_tri = vec![Vec::new(); f.elemlayer.len()];
    for (e, v) in f.elem.chunks_exact(4).enumerate() {
        if f.elemlayer[e] != 0 {
            continue;
        }
        for k in [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]] {
            if let Some(&s) = faces.get(&sorted(k.map(|i| v[i]))) {
                tet_tri[e].push(s);
            }
        }
    }
    let mut ids = std::collections::HashMap::new();
    let mut edge = Vec::new();
    let mut triedge = Vec::new();
    for t in shell {
        let te = (0..3).map(|j| {
            let (u, v) = (t[j], t[(j + 1) % 3]);
            let key = [u.min(v), u.max(v)];
            *ids.entry(key).or_insert_with(|| {
                edge.push(key);
                edge.len() - 1
            })
        });
        triedge.push(te.collect());
    }
    Surf {
        dim3: true,
        built: true,
        rad_unif: false,
        rad_pos: false,
        tri: shell.clone(),
        edge,
        triedge,
        tet_tri,
    }
}

/// A static geom of the broad phase: its box, slack, and where its features
/// are once they have been worked out.
struct Static {
    g: usize,
    ty: GeomType,
    ct: u32,
    ca: u32,
    aabb: [f64; 6],
    eps: f64,
    gv: std::ops::Range<usize>,
    ge: std::ops::Range<usize>,
    extracted: bool,
}

/// What the broad phase keeps over a step (`mjcCandTopo`).
pub struct Topo {
    pub nfv: usize,
    nfd: usize,
    any_non1d: bool,
    has_sdf: bool,
    fdyn: Vec<bool>,
    surf: Vec<Surf>,
    is_surf: Option<Vec<bool>>,
    fok: Vec<bool>,
    vcell: Option<Vec<[[i64; 3]; 2]>>,
    ptbody: Vec<Option<usize>>,
    sg: Vec<Static>,
    /// The static geoms' corners and edges, in the order they were met.
    gv: Vec<V3>,
    ge: Vec<[V3; 2]>,
}

impl Topo {
    /// A pair's geom feature as a segment.
    fn feature(&self, pair: &Pair) -> [V3; 2] {
        if pair.ty == GeomEdge {
            self.ge[pair.idx[0]]
        } else {
            [self.gv[pair.idx[0]]; 2]
        }
    }

    /// `mjc_candTopoInit`: for the flexes `flist`, whose points start at
    /// `fxadr`; `dynamic` tells the points that move.
    pub fn new(
        m: &Model,
        d: &Data,
        nfv: usize,
        dynamic: &[bool],
        flist: &[usize],
        fxadr: &[usize],
    ) -> Topo {
        let nfd = flist.len();
        let flexes: Vec<&super::flex::Flex> = flist.iter().map(|&f| &m.flexes[f]).collect();
        let nvert = |k: usize| flexes[k].vert0.len();
        let fdyn: Vec<bool> = (0..nfd)
            .map(|k| dynamic[fxadr[k]..fxadr[k] + nvert(k)].contains(&true))
            .collect();
        let surf = flexes
            .iter()
            .map(|f| match f.dim {
                3 => Surf {
                    dim3: true,
                    ..Default::default()
                },
                2 => Surf {
                    built: true,
                    tri: f.elem.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
                    edge: f.edges.clone(),
                    triedge: f.elemedge.chunks_exact(3).map(|t| t.to_vec()).collect(),
                    ..Default::default()
                },
                _ => {
                    let id: std::collections::HashMap<[usize; 2], usize> = f
                        .edges
                        .iter()
                        .enumerate()
                        .map(|(i, e)| ([e[0].min(e[1]), e[0].max(e[1])], i))
                        .collect();
                    Surf {
                        built: true,
                        edge: f.edges.clone(),
                        triedge: (f.elem.chunks_exact(2))
                            .map(|e| vec![id[&[e[0].min(e[1]), e[0].max(e[1])]]])
                            .collect(),
                        ..Default::default()
                    }
                }
            })
            .collect();
        let is_surf = flexes.iter().any(|f| f.dim == 3).then(|| {
            let mut on = vec![false; nfv];
            for (k, f) in flexes.iter().enumerate() {
                if f.dim != 3 {
                    on[fxadr[k]..fxadr[k] + nvert(k)].fill(true);
                } else {
                    for v in f.shell_tri.iter().flatten() {
                        on[fxadr[k] + v] = true;
                    }
                }
            }
            on
        });
        let mut fok = vec![false; nfd * nfd];
        let mut interp_self = false;
        for k in 0..nfd {
            for kj in 0..nfd {
                let (a, b) = (flexes[k], flexes[kj]);
                let mut ok = (fdyn[k] || fdyn[kj])
                    && !mask_filtered(a.contype, a.conaffinity, b.contype, b.conaffinity);
                if kj == k {
                    ok = ok && a.exact.selfcollide != 0;
                    if ok && a.order > 0 {
                        // Two cells an axis at most: all neighbours.
                        if !a.shell && a.cellnum.iter().all(|&n| n <= 2) {
                            ok = false;
                        } else {
                            interp_self = true;
                        }
                    }
                }
                fok[k * nfd + kj] = ok;
            }
        }
        let vcell = interp_self.then(|| {
            let mut r = vec![[[0; 3]; 2]; nfv];
            for (k, f) in flexes.iter().enumerate() {
                if f.order == 0 || !fok[k * nfd + k] {
                    continue;
                }
                for v in 0..nvert(k) {
                    r[fxadr[k] + v] = match &f.cage {
                        Some(c) => {
                            let n = c.vertnode[v];
                            [[n[0] as i64, n[1] as i64, n[2] as i64], [0; 3]]
                        }
                        None => {
                            let (lo, hi) = super::collision::vert_cell_range(f, v);
                            [lo, hi]
                        }
                    };
                }
            }
            r
        });
        let mut ptbody = Vec::with_capacity(nfv);
        for (k, f) in flexes.iter().enumerate() {
            ptbody.extend((0..nvert(k)).map(|v| {
                if f.order > 0 {
                    None
                } else {
                    Some(f.vertbody[v])
                }
            }));
        }
        let (mut all_ct, mut all_ca, mut any_non1d) = (0, 0, false);
        for f in flexes.iter().zip(&fdyn).filter(|x| *x.1).map(|x| x.0) {
            all_ct |= f.contype;
            all_ca |= f.conaffinity;
            any_non1d |= f.dim != 1;
        }
        let mut sg = Vec::new();
        for (g, geom) in m.geoms.iter().enumerate() {
            let (ct, ca) = (geom.contype, geom.conaffinity);
            if (all_ct == 0 && all_ca == 0)
                || (ct == 0 && ca == 0)
                || mask_filtered(ct, ca, all_ct, all_ca)
                || m.bodies[geom.body].weldid != 0
                || !geom_supported(if any_non1d { 2 } else { 1 }, geom.ty)
            {
                continue;
            }
            let (mut aabb, mut eps) = ([0.0; 6], 0.0);
            if geom.ty != GeomType::Plane {
                let la = super::sdf::geom_aabb(m, g);
                let (gp, r) = (d.geom_xpos[g], &d.geom_xmat[g]);
                let c = add(mat_vec(r, [la[0], la[1], la[2]]), gp);
                for k in 0..3 {
                    aabb[k] = c[k];
                    aabb[3 + k] = r[3 * k].abs() * la[3]
                        + r[3 * k + 1].abs() * la[4]
                        + r[3 * k + 2].abs() * la[5];
                }
                let scale = 1.0
                    + max_abs3(&gp)
                    + max_abs3(&la)
                    + max_abs3(&la[3..])
                    + max_abs3(&aabb)
                    + max_abs3(&aabb[3..]);
                eps = if geom.ty == GeomType::Mesh {
                    1e-6 * scale
                } else {
                    geom_box_eps(scale)
                };
            }
            sg.push(Static {
                g,
                ty: geom.ty,
                ct,
                ca,
                aabb,
                eps,
                gv: 0..0,
                ge: 0..0,
                extracted: false,
            });
        }
        Topo {
            nfv,
            nfd,
            any_non1d,
            has_sdf: sg.iter().any(|s| s.ty == GeomType::Sdf),
            fdyn,
            surf,
            is_surf,
            fok,
            vcell,
            ptbody,
            sg,
            gv: Vec::new(),
            ge: Vec::new(),
        }
    }

    /// `extractStaticGeom`.
    fn extract(&mut self, m: &Model, d: &Data, si: usize) {
        let (g, ty) = (self.sg[si].g, self.sg[si].ty);
        let (nv, ne) = (self.gv.len(), self.ge.len());
        if self.any_non1d || ty == GeomType::Sphere {
            self.gv.extend(geom_verts(m, d, g));
        }
        self.ge.extend(geom_edges(m, d, g));
        let s = &mut self.sg[si];
        s.gv = nv..self.gv.len();
        s.ge = ne..self.ge.len();
        s.extracted = true;
    }
}

/// The broad phase's inputs (`candCtx`).
pub struct Sweep<'a> {
    pub x: &'a [V3],
    pub radii: &'a [f64],
    pub thresh: f64,
    pub thresh_geom: f64,
    pub dfrom: &'a [V3],
    pub dto: &'a [V3],
    pub ghat: f64,
    /// Each point's adhesive reach from the midsurface (0 unbonded), when
    /// adhesion binds any (`mjc_candTopoBindAdhReach`).
    pub adh_reach: Option<&'a [f64]>,
    pub dynamic: &'a [bool],
    pub flist: &'a [usize],
    pub fxadr: &'a [usize],
}

struct Ctx<'a> {
    m: &'a Model,
    d: &'a Data,
    s: &'a Sweep<'a>,
    t: &'a Topo,
    /// Each point's travel; each flex's largest, its distance from where
    /// its boxes were refit, and its largest radius.
    dl: Vec<f64>,
    sweep: Vec<f64>,
    stale: Vec<f64>,
    rmax: Vec<f64>,
    /// The adhesive reaches when any is positive, and each flex's largest.
    adh_reach: Option<&'a [f64]>,
    adh_rmax: Vec<f64>,
}

impl Ctx<'_> {
    fn vert_interp_shared(&self, cage: bool, u: usize, v: usize) -> bool {
        let r = self.t.vcell.as_ref().unwrap();
        let (a, b) = (&r[u], &r[v]);
        if cage {
            return a[0].iter().any(|n| b[0].contains(n));
        }
        (0..3).all(|i| b[0][i] - a[1][i] <= 1 && a[0][i] - b[1][i] <= 1)
    }

    fn same_body(&self, u: usize, v: usize) -> bool {
        self.t.ptbody[u].is_some() && self.t.ptbody[u] == self.t.ptbody[v]
    }

    /// `addCandFF`.
    #[allow(clippy::too_many_arguments)]
    fn add_ff(
        &self,
        ty: PairType,
        idx: [usize; 4],
        bo: f64,
        pb_hint: Option<f64>,
        dist2: f64,
        lim: f64,
        known: Option<f64>,
        adh: f64,
        out: &mut Vec<Pair>,
    ) {
        let s = self.s;
        let n1 = if ty == EdgeEdge { 2 } else { 1 };
        let con = Pair { ty, idx, g: None };
        let pb = pb_hint.unwrap_or_else(|| pair_band(&con, s.radii, s.ghat));
        let mut m0 = bo + pb;
        if adh > m0 {
            m0 = adh;
        }
        let m0e = m0 * (1.0 + 1e-5) + 1e-12;
        let mut bound2 = None;
        if let Some(kb) = known {
            if pb_hint.is_none() && dist2 > m0e * m0e {
                let mbe = m0e + kb * (1.0 + 1e-5);
                if dist2 > mbe * mbe {
                    return;
                }
            }
        } else if dist2 > m0e * m0e {
            let b = closing_bound2(&idx, n1, s.dfrom, s.dto);
            bound2 = Some(b);
            if exceeds_sum_sq(dist2, m0e, b) {
                return;
            }
        }
        let p = idx.map(|v| s.x[v]);
        let mut e = [0.0; 3];
        if ty == VertTri {
            let w = tri_weights(p[0], p[1], p[2], p[3]);
            for k in 0..3 {
                e[k] = p[0][k] - (w[0] * p[1][k] + w[1] * p[2][k] + w[2] * p[3][k]);
            }
        } else {
            let (_, w) = seg_weights(p[0], p[1], p[2], p[3]);
            for k in 0..3 {
                e[k] =
                    (p[0][k] + w[0] * (p[1][k] - p[0][k])) - (p[2][k] + w[1] * (p[3][k] - p[2][k]));
            }
        }
        let dd2 = e[0] * e[0] + e[1] * e[1] + e[2] * e[2];
        if dd2 <= 0.0 {
            return;
        }
        let lim_sq = lim * (1.0 + 1e-5) + 1e-12;
        if dd2 > lim_sq * lim_sq {
            return;
        }
        if let Some(kb) = known {
            let mbe = m0e + kb * (1.0 + 1e-5);
            if dd2 > mbe * mbe {
                return;
            }
            let g = dd2.sqrt();
            if g >= lim || g >= m0 + kb {
                return;
            }
        } else {
            if bound2.is_none() && dd2 > m0e * m0e {
                bound2 = Some(closing_bound2(&idx, n1, s.dfrom, s.dto));
            }
            if bound2.is_some_and(|b| exceeds_sum_sq(dd2, m0e, b)) {
                return;
            }
            let g = dd2.sqrt();
            if g >= lim {
                return;
            }
            if g >= m0 {
                let b = bound2.unwrap_or_else(|| closing_bound2(&idx, n1, s.dfrom, s.dto));
                if b == 0.0 || g >= m0 + b.sqrt() {
                    return;
                }
            }
        }
        out.push(con);
    }

    /// `addCand`: a flex's point, triangle or edge against a static geom.
    fn add_geom(&self, con: Pair, thresh: f64, adh: f64, out: &mut Vec<Pair>) {
        let (m, d, s) = (self.m, self.d, self.s);
        let bo = band_offset(&con, s.radii);
        let pb = pair_band(&con, s.radii, s.ghat);
        // The static cutoff, raised to the adhesive reach.
        let m0 = if adh > bo + pb { adh } else { bo + pb };
        let g = con.g.unwrap();
        let gty = m.geoms[g].ty;
        // The box the primitive sweeps, against the feature.
        if con.ty != VertGeom {
            let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
            let mut finite = true;
            for (q, &v) in con.verts().iter().enumerate() {
                for c in 0..3 {
                    let x0 = s.x[v][c];
                    let x1 = x0 + (s.dto[v][c] - s.dfrom[v][c]);
                    if !x0.is_finite() || !x1.is_finite() {
                        finite = false;
                        continue;
                    }
                    let (a, b) = if x0 < x1 { (x0, x1) } else { (x1, x0) };
                    if q == 0 || a < lo[c] {
                        lo[c] = a;
                    }
                    if q == 0 || b > hi[c] {
                        hi[c] = b;
                    }
                }
            }
            if finite {
                let (mut scale, mut d2) = (0.0, 0.0);
                let feat = if con.ty == CornerTri {
                    [self.t.gv[con.idx[0]]; 2]
                } else {
                    self.t.feature(&con)
                };
                for c in 0..3 {
                    let glo = feat[0][c].min(feat[1][c]);
                    let ghi = feat[0][c].max(feat[1][c]);
                    scale += if con.ty == GeomEdge {
                        lo[c].abs() + hi[c].abs() + glo.abs() + ghi.abs()
                    } else {
                        lo[c].abs() + hi[c].abs() + glo.abs()
                    };
                    let gap = if lo[c] - ghi > glo - hi[c] {
                        lo[c] - ghi
                    } else {
                        glo - hi[c]
                    };
                    if gap > 0.0 {
                        d2 += gap * gap;
                    }
                }
                let base = bo + pb + feat_radius(m, con.g);
                let lim = base + 1e-9 * (base.abs() + scale) + 1e-12;
                if d2 > lim * lim {
                    return;
                }
            }
        } else if !matches!(gty, GeomType::Plane | GeomType::Sdf) {
            let v = con.idx[0];
            let x0 = s.x[v];
            let x1 = add(x0, sub(s.dto[v], s.dfrom[v]));
            if x0.iter().chain(&x1).all(|x| x.is_finite()) {
                let (gp, r) = (d.geom_xpos[g], &d.geom_xmat[g]);
                let la = super::sdf::geom_aabb(m, g);
                let (l0, l1) = (mat_t_vec(r, sub(x0, gp)), mat_t_vec(r, sub(x1, gp)));
                let mut scale = 0.0;
                for c in 0..3 {
                    scale +=
                        x0[c].abs() + x1[c].abs() + gp[c].abs() + la[c].abs() + la[3 + c].abs();
                }
                let base = m0;
                let rel = if gty == GeomType::Mesh { 1e-6 } else { 1e-9 };
                let lim = base + rel * (base.abs() + scale) + 1e-12;
                let mut d2 = 0.0;
                for c in 0..3 {
                    let (lo, hi) = (l0[c].min(l1[c]), l0[c].max(l1[c]));
                    let (glo, ghi) = (la[c] - la[3 + c], la[c] + la[3 + c]);
                    let gap = if lo - ghi > glo - hi {
                        lo - ghi
                    } else {
                        glo - hi
                    };
                    if gap > 0.0 {
                        d2 += gap * gap;
                    }
                }
                if d2 > lim * lim {
                    return;
                }
            }
        }
        let (gap, ..) = pair_gap(&con, m, d, s.x, self.t, s.radii, thresh);
        if gap >= bo + thresh {
            return;
        }
        let mut bound2 = 0.0;
        for &v in con.verts() {
            let e = sub(s.dto[v], s.dfrom[v]);
            let l2 = dot(e, e);
            if l2 > bound2 {
                bound2 = l2;
            }
        }
        let mut bound = if bound2 > 0.0 { bound2.sqrt() } else { 0.0 };
        if con.ty == VertGeom && gty == GeomType::Sdf {
            bound *= 2.0;
        }
        if gap < m0 + bound {
            out.push(con);
        }
    }

    /// `candVertTri`.
    #[allow(clippy::too_many_arguments)]
    fn vert_tri(
        &self,
        own: bool,
        v: usize,
        t: [usize; 3],
        pb_v: f64,
        hint: Option<(f64, f64)>,
        cells: Option<bool>,
        out: &mut Vec<Pair>,
    ) {
        if own && t.contains(&v) {
            return;
        }
        if cells.is_some_and(|cage| t.iter().any(|&a| self.vert_interp_shared(cage, v, a))) {
            return;
        }
        if t.iter().any(|&a| self.same_body(v, a)) {
            return;
        }
        let dl = &self.dl;
        let mut dlt = dl[t[0]];
        for &a in &t[1..] {
            if dl[a] > dlt {
                dlt = dl[a];
            }
        }
        let radii = self.s.radii;
        let bo = hint.map_or_else(|| radii[v] + radii[t[0]], |h| h.0);
        // The adhesive reach of any of the four, when it goes past the band.
        let mut adh = 0.0;
        if let Some(ar) = self.adh_reach {
            for a in [v, t[0], t[1], t[2]] {
                if ar[a] > adh {
                    adh = ar[a];
                }
            }
        }
        let lim = if adh > bo + pb_v {
            pad_eps(adh + dl[v] + dlt)
        } else {
            bo + pad_eps(pb_v + dl[v] + dlt)
        };
        if lim <= 0.0 {
            return;
        }
        let lim_e = pad_eps(lim);
        let x = self.s.x;
        let mut dist2 = 0.0;
        for c in 0..3 {
            let (a, b, e) = (x[t[0]][c], x[t[1]][c], x[t[2]][c]);
            let (lo, hi) = (a.min(b).min(e), a.max(b).max(e));
            let xv = x[v][c];
            let gap = if lo - xv > xv - hi { lo - xv } else { xv - hi };
            if gap > 0.0 {
                dist2 += gap * gap;
            }
        }
        if dist2 > lim_e * lim_e {
            return;
        }
        let kb = (dl[v] == 0.0 || dlt == 0.0).then(|| dl[v] + dlt);
        self.add_ff(
            VertTri,
            [v, t[0], t[1], t[2]],
            bo,
            hint.map(|h| h.1),
            dist2,
            lim,
            kb,
            adh,
            out,
        );
    }

    /// `candEdgePair`, past its stamp.
    #[allow(clippy::too_many_arguments)]
    fn edge_pair(
        &self,
        a1: usize,
        b1: usize,
        lo1: &V3,
        hi1: &V3,
        a2: usize,
        b2: usize,
        pb: f64,
        hint: Option<(f64, f64)>,
        d1: f64,
        cells: Option<bool>,
        out: &mut Vec<Pair>,
    ) {
        if a1 == a2 || a1 == b2 || b1 == a2 || b1 == b2 {
            return;
        }
        let all = [(a1, a2), (a1, b2), (b1, a2), (b1, b2)];
        if cells.is_some_and(|cage| {
            all.iter()
                .any(|&(u, v)| self.vert_interp_shared(cage, u, v))
        }) {
            return;
        }
        if all.iter().any(|&(u, v)| self.same_body(u, v)) {
            return;
        }
        let (radii, x, dl) = (self.s.radii, self.s.x, &self.dl);
        let d2 = if dl[a2] > dl[b2] { dl[a2] } else { dl[b2] };
        let the = pad_eps(pb + d1 + d2);
        let bo = hint.map_or_else(|| radii[a1] + radii[a2], |h| h.0);
        let lim = bo + the;
        if lim <= 0.0 {
            return;
        }
        let lim_e = pad_eps(lim);
        let mut dbox = 0.0;
        for c in 0..3 {
            let (lo2, hi2) = (x[a2][c].min(x[b2][c]), x[a2][c].max(x[b2][c]));
            let gap = if lo2 - hi1[c] > lo1[c] - hi2 {
                lo2 - hi1[c]
            } else {
                lo1[c] - hi2
            };
            if gap > 0.0 {
                dbox += gap * gap;
            }
        }
        if dbox > lim_e * lim_e {
            return;
        }
        let kb = (d1 == 0.0 || d2 == 0.0).then(|| d1 + d2);
        self.add_ff(
            EdgeEdge,
            [a1, b1, a2, b2],
            bo,
            hint.map(|h| h.1),
            dbox,
            lim,
            kb,
            0.0,
            out,
        );
    }

    /// Flex points against static geoms' surfaces (`candGEOMVERT`).
    fn geom_verts(&self, out: &mut Vec<Pair>) {
        let (m, d, s, t) = (self.m, self.d, self.s, self.t);
        // Each flex's box of the points that can meet a geom, and the
        // largest margin among them.
        let mut boxes: Vec<Option<([f64; 6], f64)>> = Vec::new();
        for (k, &f) in s.flist.iter().enumerate() {
            let off = s.fxadr[k];
            let (mut lo, mut hi, mut marg) = ([0.0; 3], [0.0; 3], 0.0);
            let mut n = 0;
            for v in off..off + m.flexes[f].vert0.len() {
                if !t.fdyn[k] || !s.dynamic[v] || t.is_surf.as_ref().is_some_and(|on| !on[v]) {
                    continue;
                }
                let rv = s.radii[v];
                let mut tv = s.thresh;
                if !t.has_sdf {
                    let pb = pair_band2(rv, rv, s.ghat).max(0.0);
                    tv = if s.thresh < pb || s.thresh.is_nan() {
                        s.thresh
                    } else {
                        pb
                    };
                }
                let mut mv = tv + self.dl[v] + rv;
                if let Some(ar) = self.adh_reach.filter(|ar| ar[v] > 0.0) {
                    let am = ar[v] + geom_box_eps(1.0 + ar[v] + self.dl[v]) + self.dl[v];
                    if am > mv {
                        mv = am;
                    }
                }
                if n == 0 || mv > marg || mv.is_nan() {
                    marg = mv;
                }
                for c in 0..3 {
                    if n == 0 || s.x[v][c] < lo[c] {
                        lo[c] = s.x[v][c];
                    }
                    if n == 0 || s.x[v][c] > hi[c] {
                        hi[c] = s.x[v][c];
                    }
                }
                n += 1;
            }
            boxes.push((n > 0 && !marg.is_nan()).then(|| {
                let mut b = [0.0; 6];
                for c in 0..3 {
                    b[c] = (lo[c] + hi[c]) / 2.0;
                    b[3 + c] = (hi[c] - lo[c]) / 2.0;
                }
                let scale = 1.0 + f64::abs(marg) + max_abs3(&b) + max_abs3(&b[3..]);
                (b, marg + geom_box_eps(scale))
            }));
        }
        for sg in &t.sg {
            let (gp, r) = (d.geom_xpos[sg.g], &d.geom_xmat[sg.g]);
            let pn = [r[2], r[5], r[8]];
            for (k, &f) in s.flist.iter().enumerate() {
                let Some((fb, fm)) = boxes[k] else { continue };
                let fl = &m.flexes[f];
                if !geom_supported(fl.dim, sg.ty)
                    || mask_filtered(sg.ct, sg.ca, fl.contype, fl.conaffinity)
                {
                    continue;
                }
                if sg.ty == GeomType::Plane {
                    let dmin =
                        pn[0] * (fb[0] - gp[0]) + pn[1] * (fb[1] - gp[1]) + pn[2] * (fb[2] - gp[2])
                            - (pn[0].abs() * fb[3] + pn[1].abs() * fb[4] + pn[2].abs() * fb[5]);
                    if dmin > fm {
                        continue;
                    }
                } else if !aabb_overlap(&fb, &sg.aabb, fm + sg.eps) {
                    continue;
                }
                let off = s.fxadr[k];
                for v in off..off + fl.vert0.len() {
                    if !s.dynamic[v] || t.is_surf.as_ref().is_some_and(|on| !on[v]) {
                        continue;
                    }
                    let (rv, dl, x) = (s.radii[v], self.dl[v], s.x[v]);
                    let adh_v = self
                        .adh_reach
                        .map_or(0.0, |ar| if ar[v] > 0.0 { ar[v] } else { 0.0 });
                    let con = Pair {
                        ty: VertGeom,
                        idx: [v, 0, 0, 0],
                        g: Some(sg.g),
                    };
                    if sg.ty == GeomType::Plane {
                        let g = pn[0] * (x[0] - gp[0])
                            + pn[1] * (x[1] - gp[1])
                            + pn[2] * (x[2] - gp[2]);
                        let pb = if rv < s.ghat { rv } else { s.ghat };
                        let hit = if adh_v > 0.0 {
                            let base = if adh_v > rv + pb { adh_v } else { rv + pb };
                            let tlim = if adh_v > rv + s.thresh {
                                adh_v
                            } else {
                                rv + s.thresh
                            };
                            g < tlim + dl && g < base + dl
                        } else {
                            g < rv + (s.thresh + dl) && g < rv + pb + dl
                        };
                        if hit {
                            out.push(con);
                        }
                        continue;
                    }
                    let (reach, marg) = if sg.ty == GeomType::Sdf {
                        let t_sdf = if adh_v > s.thresh { adh_v } else { s.thresh };
                        let m_sdf = if adh_v > rv + s.thresh {
                            adh_v
                        } else {
                            rv + s.thresh
                        };
                        (t_sdf + 2.0 * dl, m_sdf + dl + sg.eps)
                    } else {
                        let pb = pair_band2(rv, rv, s.ghat).max(0.0);
                        if adh_v > 0.0 && adh_v > rv + pb {
                            let tv = adh_v + geom_box_eps(1.0 + adh_v + dl);
                            (tv + dl, tv + dl + sg.eps)
                        } else {
                            let mut tv = pb + geom_box_eps(1.0 + pb + rv + dl);
                            if s.thresh < tv || s.thresh.is_nan() {
                                tv = s.thresh;
                            }
                            if adh_v > 0.0 && rv + tv < adh_v {
                                tv = adh_v - rv + geom_box_eps(1.0 + adh_v + dl);
                            }
                            (tv + dl, tv + dl + rv + sg.eps)
                        }
                    };
                    if aabb_hit(&sg.aabb, &x, &[marg; 3]) {
                        self.add_geom(con, reach, adh_v, out);
                    }
                }
            }
        }
    }
}

/// `mjc_candidatesTopo`: every pair that can come within its band along the
/// sweep, in MuJoCo's serial order.
pub fn candidates(m: &Model, d: &Data, s: &Sweep, topo: &mut Topo) -> Vec<Pair> {
    let mut out = Vec::new();
    if !m.opt.constraint || !m.opt.contact {
        return out;
    }
    let nfd = topo.nfd;
    let nfv = topo.nfv;
    let (mut dl, mut sweep, mut stale, mut rmax) = (
        vec![0.0; nfv],
        vec![0.0; nfd],
        vec![0.0; nfd],
        vec![0.0; nfd],
    );
    for k in 0..nfd {
        let f = s.flist[k];
        let off = s.fxadr[k];
        let n = m.flexes[f].vert0.len();
        let (mut sw2, mut st2) = (0.0, 0.0);
        let (mut rlo, mut rm) = if n > 0 {
            (s.radii[off], s.radii[off])
        } else {
            (0.0, 0.0)
        };
        for lv in 0..n {
            let v = off + lv;
            rlo = if s.radii[v] < rlo { s.radii[v] } else { rlo };
            rm = if s.radii[v] > rm { s.radii[v] } else { rm };
            if !topo.fdyn[k] {
                continue;
            }
            let e = sub(s.dto[v], s.dfrom[v]);
            let dd2 = dot(e, e);
            let e = sub(s.x[v], d.flexvert_xpos[f][lv]);
            let ss2 = dot(e, e);
            dl[v] = if dd2 > 0.0 { dd2.sqrt() } else { 0.0 };
            sw2 = if dd2 > sw2 { dd2 } else { sw2 };
            st2 = if ss2 > st2 { ss2 } else { st2 };
        }
        sweep[k] = if sw2 > 0.0 { sw2.sqrt() } else { 0.0 };
        stale[k] = if st2 > 0.0 { st2.sqrt() } else { 0.0 };
        topo.surf[k].rad_unif = rlo == rm;
        topo.surf[k].rad_pos = n > 0 && rlo > 0.0;
        rmax[k] = rm;
    }
    let has_bvh =
        |k: usize| !d.flex_bvh[s.flist[k]].is_empty() && !m.flexes[s.flist[k]].elem.is_empty();
    // Each flex's largest adhesive reach, and whether any is positive.
    let mut adh_rmax = vec![0.0; nfd];
    if let Some(ar) = s.adh_reach {
        for k in 0..nfd {
            let off = s.fxadr[k];
            for lv in 0..m.flexes[s.flist[k]].vert0.len() {
                if ar[off + lv] > adh_rmax[k] {
                    adh_rmax[k] = ar[off + lv];
                }
            }
        }
    }
    let adh_reach = s.adh_reach.filter(|_| adh_rmax.iter().any(|&a| a > 0.0));

    // The static geoms whose boxes meet each flex's, in the geoms' order;
    // their features are worked out as they are first met.
    let mut reach = vec![None; nfd];
    for k in 0..nfd {
        let f = s.flist[k];
        if topo.fdyn[k] && has_bvh(k) {
            let ra = &d.flex_bvh[f][0];
            reach[k] = geom_box_reach(
                s.thresh_geom,
                rmax[k],
                m.flexes[f].radius,
                s.ghat,
                sweep[k],
                stale[k],
                ra,
            );
        }
    }
    let mut hits: Vec<Vec<usize>> = vec![Vec::new(); nfd];
    for si in 0..topo.sg.len() {
        if !matches!(
            topo.sg[si].ty,
            GeomType::Sphere | GeomType::Capsule | GeomType::Box | GeomType::Mesh
        ) {
            continue;
        }
        for k in 0..nfd {
            let Some((box_g, eps)) = reach[k] else {
                continue;
            };
            let fl = &m.flexes[s.flist[k]];
            let sg = &topo.sg[si];
            if mask_filtered(sg.ct, sg.ca, fl.contype, fl.conaffinity)
                || !aabb_overlap(
                    &d.flex_bvh[s.flist[k]][0],
                    &sg.aabb,
                    (box_g + eps) + eps + sg.eps,
                )
            {
                continue;
            }
            if !sg.extracted {
                topo.extract(m, d, si);
            }
            let sg = &topo.sg[si];
            if sg.gv.is_empty() && sg.ge.is_empty() {
                break;
            }
            if (!sg.gv.is_empty() && (fl.dim != 1 || sg.ty == GeomType::Sphere))
                || !sg.ge.is_empty()
            {
                hits[k].push(si);
            }
        }
    }

    // The pairs of flexes whose boxes can meet.
    let mut fok = vec![false; nfd * nfd];
    for k in 0..nfd {
        for kj in 0..=k {
            let mut ok = topo.fok[k * nfd + kj];
            if ok {
                if !has_bvh(k) || !has_bvh(kj) {
                    ok = false;
                } else if kj < k {
                    let (fk, fj) = (s.flist[k], s.flist[kj]);
                    let (rk, rj) = (rmax[k], rmax[kj]);
                    let dr = |r: f64, f: usize| {
                        if r > m.flexes[f].radius {
                            r - m.flexes[f].radius
                        } else {
                            0.0
                        }
                    };
                    let rb =
                        pair_band_flex_max(topo.surf[k].rad_pos, rk, topo.surf[kj].rad_pos, rj);
                    let mut pad = pair_band_upper(rb, 0.0, false, s.ghat)
                        + sweep[k]
                        + sweep[kj]
                        + stale[k]
                        + stale[kj]
                        + dr(rk, fk)
                        + dr(rj, fj);
                    if adh_reach.is_some() && (m.flexes[fk].dim >= 2 || m.flexes[fj].dim >= 2) {
                        let adh_pair = adh_rmax[k].max(adh_rmax[kj]);
                        if adh_pair > 0.0 {
                            let rsum = m.flexes[fk].radius + m.flexes[fj].radius;
                            let adh_pad = adh_pair - rsum
                                + geom_box_eps(adh_pair + rsum)
                                + sweep[k]
                                + sweep[kj]
                                + stale[k]
                                + stale[kj];
                            if adh_pad > pad {
                                pad = adh_pad;
                            }
                        }
                    }
                    ok = aabb_overlap(&d.flex_bvh[fk][0], &d.flex_bvh[fj][0], pad_eps(pad));
                }
            }
            fok[k * nfd + kj] = ok;
            fok[kj * nfd + k] = ok;
        }
    }
    for k in 0..nfd {
        if !topo.surf[k].built
            && (!hits[k].is_empty() || fok[k * nfd..(k + 1) * nfd].contains(&true))
        {
            let (unif, pos) = (topo.surf[k].rad_unif, topo.surf[k].rad_pos);
            topo.surf[k] = build_dim3(&m.flexes[s.flist[k]]);
            topo.surf[k].rad_unif = unif;
            topo.surf[k].rad_pos = pos;
        }
    }

    let cx = Ctx {
        m,
        d,
        s,
        t: topo,
        dl,
        sweep,
        stale,
        rmax,
        adh_reach,
        adh_rmax,
    };
    cx.geom_verts(&mut out);
    let mut outel = Vec::new();
    let mut stamp: Vec<usize> = vec![0; topo.surf.iter().map(|s| s.edge.len()).max().unwrap_or(0)];
    let mut qid = 0;
    for k in 0..nfd {
        if !has_bvh(k) {
            continue;
        }
        let f = s.flist[k];
        let fl = &m.flexes[f];
        let off = s.fxadr[k];
        let sk = &topo.surf[k];
        let at = |t: [usize; 3]| t.map(|v| off + v);
        if let Some((box_g, eps)) = reach[k] {
            let reach_g = s.thresh_geom + cx.sweep[k];
            let pad = |g: usize| {
                let fr = feat_radius(m, Some(g));
                ((box_g + eps) + fr) + geom_box_eps(fr)
            };
            // Corners against triangles (a rope's segments), then edges
            // against edges.
            for &si in &hits[k] {
                let sg = &topo.sg[si];
                if fl.dim == 1 && sg.ty != GeomType::Sphere {
                    continue;
                }
                for c in sg.gv.clone() {
                    bvh_box(m, d, f, &topo.gv[c], &[pad(sg.g); 3], &mut outel);
                    for &e in &outel {
                        if sk.dim3 || fl.dim == 2 {
                            let one = [e];
                            let tris: &[usize] = if sk.dim3 { &sk.tet_tri[e] } else { &one };
                            for &t in tris {
                                let t = at(sk.tri[t]);
                                cx.add_geom(
                                    Pair {
                                        ty: CornerTri,
                                        idx: [c, t[0], t[1], t[2]],
                                        g: Some(sg.g),
                                    },
                                    reach_g,
                                    0.0,
                                    &mut out,
                                );
                            }
                        } else {
                            let idx = [c, off + fl.elem[2 * e], off + fl.elem[2 * e + 1], 0];
                            cx.add_geom(
                                Pair {
                                    ty: CornerEdge,
                                    idx,
                                    g: Some(sg.g),
                                },
                                reach_g,
                                0.0,
                                &mut out,
                            );
                        }
                    }
                }
            }
            for &si in &hits[k] {
                let sg = &topo.sg[si];
                for c in sg.ge.clone() {
                    let [p0, p1] = topo.ge[c];
                    let bx = pad(sg.g);
                    let (mut qc, mut qh) = ([0.0; 3], [0.0; 3]);
                    for j in 0..3 {
                        qc[j] = (p0[j] + p1[j]) / 2.0;
                        qh[j] = (p1[j] - p0[j]).abs() / 2.0 + bx;
                    }
                    bvh_box(m, d, f, &qc, &qh, &mut outel);
                    qid += 1;
                    for &e in &outel {
                        let one = [e];
                        let tris: &[usize] = if sk.dim3 { &sk.tet_tri[e] } else { &one };
                        for &e2 in tris.iter().flat_map(|&t| &sk.triedge[t]) {
                            if stamp[e2] == qid {
                                continue;
                            }
                            stamp[e2] = qid;
                            let idx = [c, off + sk.edge[e2][0], off + sk.edge[e2][1], 0];
                            cx.add_geom(
                                Pair {
                                    ty: GeomEdge,
                                    idx,
                                    g: Some(sg.g),
                                },
                                reach_g,
                                0.0,
                                &mut out,
                            );
                        }
                    }
                }
            }
        }
        // The flex pairs: how far apart their boxes may be, and the hints
        // that uniform radii give.
        let setup = |qt: usize, qe: usize, vert: bool| {
            let (rk, rj) = (cx.rmax[qt], cx.rmax[qe]);
            let radius = m.flexes[s.flist[qt]].radius;
            let dr = if rk > radius { rk - radius } else { 0.0 };
            let hint = (topo.surf[qt].rad_unif && topo.surf[qe].rad_unif)
                .then(|| (rj + rk, pair_band2(rj, rk, s.ghat)));
            let rb = pair_band_flex_max(topo.surf[qt].rad_pos, rk, topo.surf[qe].rad_pos, rj);
            let mut pad = pair_band_upper(rb, 0.0, false, s.ghat)
                + cx.sweep[qe]
                + cx.sweep[qt]
                + rj
                + cx.stale[qt]
                + dr;
            if vert && cx.adh_reach.is_some() {
                let adh_pair = cx.adh_rmax[qe].max(cx.adh_rmax[qt]);
                if adh_pair > 0.0 {
                    let adh_pad = adh_pair - radius
                        + geom_box_eps(adh_pair + radius)
                        + cx.sweep[qe]
                        + cx.sweep[qt]
                        + cx.stale[qt];
                    if adh_pad > pad {
                        pad = adh_pad;
                    }
                }
            }
            let ft = &m.flexes[s.flist[qt]];
            let cells = (qt == qe && topo.vcell.is_some() && ft.order > 0).then_some(ft.shell);
            (hint, pad_eps(pad), dr, cells)
        };
        if fl.dim >= 2 {
            for kv in (0..nfd).filter(|kv| fok[k * nfd + kv]) {
                let (hint, root_pad, dr, cells) = setup(k, kv, true);
                for v in s.fxadr[kv]..s.fxadr[kv] + m.flexes[s.flist[kv]].vert0.len() {
                    if topo.is_surf.as_ref().is_some_and(|on| !on[v])
                        || !aabb_hit(&d.flex_bvh[f][0], &s.x[v], &[root_pad; 3])
                    {
                        continue;
                    }
                    let rv = s.radii[v];
                    let pb = pair_band_upper(rv, cx.rmax[k], topo.surf[k].rad_pos, s.ghat);
                    let mut bv = pb + cx.dl[v] + cx.sweep[k] + rv + cx.stale[k] + dr;
                    if let Some(ar) = cx.adh_reach {
                        let adh_v = if ar[v] > 0.0 { ar[v] } else { 0.0 };
                        let adh_vk = adh_v.max(cx.adh_rmax[k]);
                        if adh_vk > 0.0 {
                            let rk = fl.radius;
                            let bv_adh = adh_vk - rk
                                + geom_box_eps(adh_vk + rk)
                                + cx.dl[v]
                                + cx.sweep[k]
                                + cx.stale[k];
                            if bv_adh > bv {
                                bv = bv_adh;
                            }
                        }
                    }
                    let bv = pad_eps(bv);
                    bvh_box(m, d, f, &s.x[v], &[bv; 3], &mut outel);
                    for &e in &outel {
                        let one = [e];
                        let tris: &[usize] = if sk.dim3 { &sk.tet_tri[e] } else { &one };
                        for &t in tris {
                            cx.vert_tri(kv == k, v, at(sk.tri[t]), pb, hint, cells, &mut out);
                        }
                    }
                }
            }
        }
        for kj in (0..=k).filter(|kj| fok[k * nfd + kj]) {
            // The smaller set of edges asks the larger flex.
            let (mut qt, mut qe) = (k, kj);
            if kj < k && topo.surf[k].edge.len() < topo.surf[kj].edge.len() {
                (qt, qe) = (kj, k);
            }
            let ft = s.flist[qt];
            let (st, sq) = (&topo.surf[qt], &topo.surf[qe]);
            let (hint, root_pad, dr, cells) = setup(qt, qe, false);
            let (offt, offq) = (s.fxadr[qt], s.fxadr[qe]);
            for (e1, ed) in sq.edge.iter().enumerate() {
                let (a1, b1) = (offq + ed[0], offq + ed[1]);
                let (xa, xb) = (s.x[a1], s.x[b1]);
                let (mut lo1, mut hi1, mut qc, mut qh) = ([0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3]);
                for j in 0..3 {
                    lo1[j] = if xa[j] < xb[j] { xa[j] } else { xb[j] };
                    hi1[j] = if xa[j] > xb[j] { xa[j] } else { xb[j] };
                    qc[j] = (xa[j] + xb[j]) / 2.0;
                    qh[j] = (hi1[j] - lo1[j]) / 2.0;
                }
                if !aabb_hit(&d.flex_bvh[ft][0], &qc, &qh.map(|h| h + root_pad)) {
                    continue;
                }
                let r1 = if s.radii[a1] > s.radii[b1] {
                    s.radii[a1]
                } else {
                    s.radii[b1]
                };
                let pb = pair_band_upper(r1, cx.rmax[qt], topo.surf[qt].rad_pos, s.ghat);
                let d1 = if cx.dl[a1] > cx.dl[b1] {
                    cx.dl[a1]
                } else {
                    cx.dl[b1]
                };
                let pad = pad_eps(pb + d1 + cx.sweep[qt] + r1 + cx.stale[qt] + dr);
                bvh_box(m, d, ft, &qc, &qh.map(|h| h + pad), &mut outel);
                qid += 1;
                for &e in &outel {
                    let one = [e];
                    let tris: &[usize] = if st.dim3 { &st.tet_tri[e] } else { &one };
                    for &e2 in tris.iter().flat_map(|&t| &st.triedge[t]) {
                        if (qt == qe && e2 <= e1) || stamp[e2] == qid {
                            continue;
                        }
                        stamp[e2] = qid;
                        let (a2, b2) = (offt + st.edge[e2][0], offt + st.edge[e2][1]);
                        cx.edge_pair(a1, b1, &lo1, &hi1, a2, b2, pb, hint, d1, cells, &mut out);
                    }
                }
            }
        }
    }
    out
}
