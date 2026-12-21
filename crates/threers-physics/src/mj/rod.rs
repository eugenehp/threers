//! 1D flex rods (MuJoCo's "1D rod bending", `engine_core_util.c`, and
//! `mj_flexPassiveBend1D`): a `dim="1"` flex with a positive Young's modulus
//! is a discrete elastic rod (Bergou et al.). Its bending data
//! (`flex_bending`) is a count, then `mjROD_HINGE_SIZE` numbers per record; an
//! open chain whose edges carry twist hinges (`<name>_twist_<e>`, made by
//! flexcomp) is evaluated as a whole (`rodChain`), each edge keeping its
//! tangent and reference director across steps in `mjData.plastic` (here
//! `Data::rod_state`).

use super::math::*;
use super::model::*;
use super::Data;

/// `mjROD_HINGE_SIZE`: a single hinge is
/// `[v0, v1, v2, -1, k1, k2 - k1, kb0, twist_jnt, kt, box_b]`; a pair of
/// curved hinges sharing edge (v1, v2) of a twistless rod is
/// `[v0, v1, v2, v3, k1, k2, kb0_1, kb0_2, kt cos(dphi0), kt sin(dphi0)]`.
pub const HINGE: usize = 10;
/// `mjROD_SMOOTH`.
const SMOOTH: f64 = 1e-4;
/// `kRodStraightTol`: a reference hinge bent by more is curved.
const STRAIGHT_TOL: f64 = 1e-4;

/// `mj_rodHinge`: the curvature binormal `kb = 2 e0 × e1 / (|e0||e1| + e0·e1)`
/// of hinge (xa, xv, xb) and its Jacobian (3×9, columns xa, xv, xb); none
/// when the hinge is degenerate or folded.
pub fn hinge(xa: V3, xv: V3, xb: V3) -> Option<(V3, [f64; 27])> {
    let e0 = sub(xv, xa);
    let e1 = sub(xb, xv);
    let (l0, l1) = (norm(e0), norm(e1));
    let denom = l0 * l1 + dot(e0, e1);
    if l0 < MINVAL || l1 < MINVAL || denom < MINVAL {
        return None;
    }
    let kb = scl(cross(e0, e1), 2.0 / denom);
    // Gradients of denom with respect to e0 and e1.
    let g0 = add(scl(e0, l1 / l0), e1);
    let g1 = add(scl(e1, l0 / l1), e0);
    // A0 = d(kb)/d(e0) = (-2[e1]x - kb g0') / denom, A1 = (2[e0]x - kb g1') / denom.
    let mut a0 = [0.0, e1[2], -e1[1], -e1[2], 0.0, e1[0], e1[1], -e1[0], 0.0];
    let mut a1 = [0.0, -e0[2], e0[1], e0[2], 0.0, -e0[0], -e0[1], e0[0], 0.0];
    for r in 0..3 {
        for c in 0..3 {
            a0[3 * r + c] = (2.0 * a0[3 * r + c] - kb[r] * g0[c]) / denom;
            a1[3 * r + c] = (2.0 * a1[3 * r + c] - kb[r] * g1[c]) / denom;
        }
    }
    // J = [-A0, A0 - A1, A1].
    let mut j = [0.0; 27];
    for r in 0..3 {
        for c in 0..3 {
            j[9 * r + c] = -a0[3 * r + c];
            j[9 * r + 3 + c] = a0[3 * r + c] - a1[3 * r + c];
            j[9 * r + 6 + c] = a1[3 * r + c];
        }
    }
    Some((kb, j))
}

/// `mj_rodHingeWeights`: the single hinge energy's gradient `g`, Hessian `Wk`
/// and Rayleigh damping weight `Wd` in kb space, all with the factor 2k.
pub fn hinge_weights(kb: V3, k: f64, kb0: f64) -> (V3, [f64; 9], [f64; 9]) {
    let r = norm(kb);
    let mut n = [0.0; 3];
    if r >= MINVAL {
        n = scl(kb, 1.0 / r);
    }
    let (mut wk, mut wd) = ([0.0; 9], [0.0; 9]);
    // Straight reference: energy k |kb|^2.
    if kb0 == 0.0 {
        for i in 0..3 {
            for j in 0..3 {
                let w = if i == j { 2.0 * k } else { 0.0 };
                wk[3 * i + j] = w;
                wd[3 * i + j] = if r < MINVAL { w } else { 2.0 * k * n[i] * n[j] };
            }
        }
        return (scl(kb, 2.0 * k), wk, wd);
    }
    // Curved reference: energy k (rho - gam)^2 kb0^2, smoothed at kb = 0.
    let e2 = SMOOTH * SMOOTH;
    let gam = (1.0 + e2).sqrt();
    let c = r / kb0;
    let rho2 = c * c + e2;
    let rho = rho2.sqrt();
    let s = 1.0 - gam / rho;
    // The Hessian, tangential and radial, clamped to be semidefinite.
    let tang = s.max(0.0);
    let rad = (1.0 - gam * e2 / (rho * rho2)).max(0.0);
    for i in 0..3 {
        for j in 0..3 {
            let delta = if i == j { 1.0 } else { 0.0 };
            if r >= MINVAL {
                wk[3 * i + j] = 2.0 * k * (tang * (delta - n[i] * n[j]) + rad * n[i] * n[j]);
            }
            wd[3 * i + j] = if r < MINVAL {
                2.0 * k * delta
            } else {
                2.0 * k * n[i] * n[j]
            };
        }
    }
    (scl(kb, 2.0 * k * s), wk, wd)
}

/// `mj_rodPair`: the curvature binormals of hinges (x0, x1, x2) and
/// (x1, x2, x3) in a frame orthogonal to their shared edge, and their
/// Jacobian (4×12); none when either hinge is degenerate.
pub(super) fn pair(x0: V3, x1: V3, x2: V3, x3: V3) -> Option<([f64; 4], [f64; 48])> {
    let (kba, ja) = hinge(x0, x1, x2)?;
    let (kbb, jb) = hinge(x1, x2, x3)?;
    // `rodEdgeFrame`.
    let mut t = sub(x2, x1);
    if normalize(&mut t) < MINVAL {
        return None;
    }
    let mut frame = [t[0], t[1], t[2], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    make_frame(&mut frame);
    let u = [frame[3], frame[4], frame[5]];
    let v = [frame[6], frame[7], frame[8]];
    let om = [dot(kba, u), dot(kba, v), dot(kbb, u), dot(kbb, v)];
    let mut j = [0.0; 48];
    for k in 0..9 {
        j[k] = u[0] * ja[k] + u[1] * ja[9 + k] + u[2] * ja[18 + k];
        j[12 + k] = v[0] * ja[k] + v[1] * ja[9 + k] + v[2] * ja[18 + k];
        j[27 + k] = u[0] * jb[k] + u[1] * jb[9 + k] + u[2] * jb[18 + k];
        j[39 + k] = v[0] * jb[k] + v[1] * jb[9 + k] + v[2] * jb[18 + k];
    }
    Some((om, j))
}

/// `mj_rodPairWeights`: a hinge pair's energy gradient and Rayleigh
/// damping weight in om space; `prm` is its rest, the two curvatures and
/// the torsion about the shared edge, `kt` times its cosine and sine.
pub(super) fn pair_weights(
    om: &[f64; 4],
    w0: f64,
    w1: f64,
    prm: &[f64; 4],
) -> ([f64; 4], [f64; 16]) {
    let [r0a, r0b, tc, ts] = *prm;
    let kt = (tc * tc + ts * ts).sqrt();
    let (mut g, mut wd) = ([0.0; 4], [0.0; 16]);
    if w0 <= 0.0 && w1 <= 0.0 && kt <= 0.0 {
        return (g, wd);
    }
    let e2 = SMOOTH * SMOOTH;
    let gam = (1.0 + e2).sqrt();
    // Each hinge: its smoothed curvature, unit binormal, smoothed unit
    // binormal `alp·om` and that one's 2×2 Jacobian.
    let side = |o: [f64; 2], r0: f64| {
        let r = (o[0] * o[0] + o[1] * o[1]).sqrt();
        let n = if r >= MINVAL {
            [o[0] / r, o[1] / r]
        } else {
            [0.0; 2]
        };
        let c = if r0 > 0.0 { r / r0 } else { 0.0 };
        let rho2 = c * c + e2;
        let rho = rho2.sqrt();
        let s = if r0 > 0.0 { 1.0 - gam / rho } else { 1.0 };
        let alp = if r0 > 0.0 { gam / (rho * r0) } else { 0.0 };
        let sc = c * c / rho2;
        let jac = [
            alp * (1.0 - sc * n[0] * n[0]),
            -alp * sc * n[0] * n[1],
            -alp * sc * n[1] * n[0],
            alp * (1.0 - sc * n[1] * n[1]),
        ];
        (r, n, c, rho, s, alp, [alp * o[0], alp * o[1]], jac)
    };
    let (ra, na, ca, rhoa, sa, alpa, nta, ma) = side([om[0], om[1]], r0a);
    let (rb, nb, cb, rhob, sb, alpb, ntb, mb) = side([om[2], om[3]], r0b);
    // Bending along each binormal, torsion `kt |R(dphi0) nta - ntb|²`.
    let da = [
        kt * nta[0] - (tc * ntb[0] + ts * ntb[1]),
        kt * nta[1] - (-ts * ntb[0] + tc * ntb[1]),
    ];
    let db = [
        kt * ntb[0] - (tc * nta[0] - ts * nta[1]),
        kt * ntb[1] - (ts * nta[0] + tc * nta[1]),
    ];
    g[0] = 2.0 * w0 * sa * om[0] + 2.0 * (ma[0] * da[0] + ma[1] * da[1]);
    g[1] = 2.0 * w0 * sa * om[1] + 2.0 * (ma[2] * da[0] + ma[3] * da[1]);
    g[2] = 2.0 * w1 * sb * om[2] + 2.0 * (mb[0] * db[0] + mb[1] * db[1]);
    g[3] = 2.0 * w1 * sb * om[3] + 2.0 * (mb[2] * db[0] + mb[3] * db[1]);
    // Damping: the curvatures' rates along the binormals and the
    // dihedral's, so that turning about the edges is not damped.
    let mut qd = [0.0; 4];
    if ra >= MINVAL && rb >= MINVAL && r0a > 0.0 && r0b > 0.0 {
        let (sca, scb) = (alpa * (cb / rhob), alpb * (ca / rhoa));
        qd = [sca * na[1], -sca * na[0], -scb * nb[1], scb * nb[0]];
    }
    for i in 0..2 {
        for j in 0..2 {
            let delta = if i == j { 1.0 } else { 0.0 };
            wd[4 * i + j] = if ra < MINVAL {
                2.0 * w0 * delta
            } else {
                2.0 * w0 * na[i] * na[j]
            };
            wd[4 * (i + 2) + (j + 2)] = if rb < MINVAL {
                2.0 * w1 * delta
            } else {
                2.0 * w1 * nb[i] * nb[j]
            };
        }
    }
    for i in 0..4 {
        for j in 0..4 {
            wd[4 * i + j] += 2.0 * kt * qd[i] * qd[j];
        }
    }
    (g, wd)
}

/// `rodPairEnergy`.
fn pair_energy(om: &[f64; 4], w0: f64, w1: f64, prm: &[f64; 4]) -> f64 {
    let [r0a, r0b, tc, ts] = *prm;
    let kt = (tc * tc + ts * ts).sqrt();
    if w0 <= 0.0 && w1 <= 0.0 && kt <= 0.0 {
        return 0.0;
    }
    let e2 = SMOOTH * SMOOTH;
    let gam = (1.0 + e2).sqrt();
    let mut energy = 0.0;
    let mut side = |o: [f64; 2], r0: f64, w: f64| {
        let r2 = o[0] * o[0] + o[1] * o[1];
        if r0 > 0.0 {
            let c = r2.sqrt() / r0;
            let rho = (c * c + e2).sqrt();
            let diff = (rho - gam) * r0;
            energy += w * diff * diff;
            rho
        } else {
            energy += w * r2;
            0.0
        }
    };
    let rhoa = side([om[0], om[1]], r0a, w0);
    let rhob = side([om[2], om[3]], r0b, w1);
    if kt > 0.0 {
        let alpa = if r0a > 0.0 { gam / (rhoa * r0a) } else { 0.0 };
        let alpb = if r0b > 0.0 { gam / (rhob * r0b) } else { 0.0 };
        let nta = [alpa * om[0], alpa * om[1]];
        let ntb = [alpb * om[2], alpb * om[3]];
        let rna = [
            (tc * nta[0] - ts * nta[1]) / kt,
            (ts * nta[0] + tc * nta[1]) / kt,
        ];
        let (dx, dy) = (rna[0] - ntb[0], rna[1] - ntb[1]);
        energy += kt * (dx * dx + dy * dy);
    }
    energy
}

/// What has yielded of a rod that is not a twisting chain: an offset of
/// each vertex's rest curvature, then of each pair's rest torsion.
pub(super) fn loose_state<'a>(f: &super::flex::Flex, d: &'a Data, fi: usize) -> Option<&'a [f64]> {
    (f.plastic_mode & 1 != 0 && !has_twist(f)).then(|| d.rod_state[fi].as_slice())
}

/// `mj_rodSingleKb0`: a single hinge's rest curvature, yield included.
pub(super) fn single_kb0(hg: &[f64], yielded: Option<&[f64]>) -> f64 {
    match yielded {
        Some(p) => f64::max(0.0, hg[6] + p[hg[1] as usize]),
        None => hg[6],
    }
}

/// `mj_rodPairPrm`: hinge pair h's rest, yield included.
pub(super) fn pair_prm(
    f: &super::flex::Flex,
    h: usize,
    hg: &[f64],
    yielded: Option<&[f64]>,
) -> [f64; 4] {
    let mut prm = [hg[6], hg[7], hg[8], hg[9]];
    if let Some(p) = yielded {
        prm[0] = f64::max(0.0, prm[0] + p[hg[1] as usize]);
        prm[1] = f64::max(0.0, prm[1] + p[hg[2] as usize]);
        if h < f.edges.len() {
            let dphi = p[f.vertbody.len() + h];
            if dphi != 0.0 {
                let (cp, sp) = (dphi.cos(), dphi.sin());
                let (tc, ts) = (prm[2], prm[3]);
                prm[2] = tc * cp - ts * sp;
                prm[3] = ts * cp + tc * sp;
            }
        }
    }
    prm
}

/// `mj_rodBoxSize`: the half-sizes (a >= b) of a rod's box section, none
/// for a round one.
pub fn box_size(f: &super::flex::Flex) -> Option<[f64; 2]> {
    if f.dim != 1 || f.rod.is_empty() || f.rod[0] as i64 <= 0 {
        return None;
    }
    let hg = &f.rod[1..];
    if hg[3] >= 0.0 || hg[4] <= 0.0 || hg[9] == 0.0 {
        return None;
    }
    let b = hg[9].abs();
    let a = b * f64::max(1.0, 1.0 + hg[5] / hg[4]).sqrt();
    Some([a, b])
}

/// `rodParallelTransport`: unit `u_in` (orthogonal to `t_from`) carried to
/// `t_to` by the minimal rotation, and `v = t_to × u`; none when antipodal.
fn parallel_transport(t_from: V3, t_to: V3, u_in: V3) -> Option<(V3, V3)> {
    let denom = 1.0 + dot(t_from, t_to);
    if denom < MINVAL {
        return None;
    }
    let sum = add(t_from, t_to);
    let scale = dot(t_to, u_in) / denom;
    let mut u = add_scl(u_in, sum, -scale);
    normalize(&mut u);
    Some((u, cross(t_to, u)))
}

/// `rodAnyNormal`: some unit normal u of unit t, and v = t × u.
fn any_normal(t: V3) -> (V3, V3) {
    let mut frame = [t[0], t[1], t[2], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    make_frame(&mut frame);
    let u = [frame[3], frame[4], frame[5]];
    (u, cross(t, u))
}

/// `rodBodyPose0`: a body's pose at qpos0 (slides and hinges at 0).
fn body_pose0(m: &Model, b: usize) -> (V3, Q4) {
    if b == 0 {
        return ([0.0; 3], [1.0, 0.0, 0.0, 0.0]);
    }
    let mut pos = m.bodies[b].pos;
    let mut quat = m.bodies[b].quat;
    let mut cur = m.bodies[b].parent;
    while cur > 0 {
        let p = rot_vec_quat(pos, m.bodies[cur].quat);
        pos = add(p, m.bodies[cur].pos);
        quat = quat_mul(m.bodies[cur].quat, quat);
        cur = m.bodies[cur].parent;
    }
    (pos, quat)
}

/// `rodVertPos0`: a flex vertex's world position at qpos0.
fn vert_pos0(m: &Model, fi: usize, v: usize) -> V3 {
    let f = &m.flexes[fi];
    let (mut xpos0, xquat0) = body_pose0(m, f.vertbody[v]);
    let off = if f.centered { [0.0; 3] } else { f.vert[v] };
    if off[0] != 0.0 || off[1] != 0.0 || off[2] != 0.0 {
        xpos0 = add(xpos0, rot_vec_quat(off, xquat0));
    }
    xpos0
}

/// `rodEdgeTwistJnt`: the twist hinge of chain edge e (0..=nhinge); edge
/// 0's (a free root) is the joint of edge 1 less one.
fn edge_twist_jnt(b: &[f64], nhinge: usize, root_clamped: bool, e: usize) -> Option<usize> {
    if e > nhinge {
        return None;
    }
    if e == 0 {
        let h0 = &b[1..];
        if h0[3] >= 0.0 {
            return None;
        }
        let jnt1 = h0[7] as i64;
        return (!root_clamped && jnt1 >= 1).then(|| (jnt1 - 1) as usize);
    }
    let h = &b[1 + HINGE * (e - 1)..];
    if h[3] >= 0.0 {
        return None;
    }
    let j = h[7] as i64;
    (j >= 0).then_some(j as usize)
}

/// `rodRootClamped`: the chain's first edge has both vertices on one body.
fn root_clamped(f: &super::flex::Flex) -> bool {
    f.vertbody[f.rod[1] as usize] == f.vertbody[f.rod[2] as usize]
}

/// `rodTailClamped`: likewise the last edge, of a chain of two hinges or more.
fn tail_clamped(f: &super::flex::Flex) -> bool {
    let nhinge = f.rod[0] as usize;
    if nhinge < 2 {
        return false;
    }
    let last = &f.rod[1 + HINGE * (nhinge - 1)..];
    f.vertbody[last[1] as usize] == f.vertbody[last[2] as usize]
}

/// `mj_rodChainTwistJnt`: the twist hinge of chain edge c, if any.
pub fn chain_twist_jnt(m: &Model, fi: usize, c: usize) -> Option<usize> {
    let f = &m.flexes[fi];
    if f.dim != 1 || f.rod.is_empty() {
        return None;
    }
    let nhinge = f.rod[0] as usize;
    if nhinge == 0 || f.rod[1 + 3] >= 0.0 {
        return None;
    }
    edge_twist_jnt(&f.rod, nhinge, root_clamped(f), c).filter(|&j| j < m.joints.len())
}

/// `mj_rodHasTwist`: an open chain of single hinges with per-edge twist
/// hinges or a box section.
pub fn has_twist(f: &super::flex::Flex) -> bool {
    if f.dim != 1 || f.order != 0 || f.elem.is_empty() || f.rod.is_empty() {
        return false;
    }
    let b = &f.rod;
    let nhinge = b[0] as usize;
    if nhinge == 0 {
        return false;
    }
    for h in 0..nhinge {
        let hinge = &b[1 + HINGE * h..];
        if hinge[3] >= 0.0 {
            return false;
        }
        if h > 0 {
            let prev = &b[1 + HINGE * (h - 1)..];
            if hinge[0] as i64 != prev[1] as i64 || hinge[1] as i64 != prev[2] as i64 {
                return false;
            }
        }
    }
    let hinge0 = &b[1..];
    let last = &b[1 + HINGE * (nhinge - 1)..];
    if last[1] as i64 == hinge0[0] as i64 || last[2] as i64 == hinge0[0] as i64 {
        return false;
    }
    hinge0[7] >= 0.0 || last[7] >= 0.0 || hinge0[9] != 0.0
}

/// `mj_rodStateSize`: for a twisting chain 6 per edge (its tangent and
/// reference director), then each hinge's unwrapped reference twist, then
/// three rest offsets per hinge if it yields (two curvatures and a twist);
/// for any other rod that yields one per vertex and per edge.
pub fn state_size(f: &super::flex::Flex) -> usize {
    let yields = f.plastic_mode & 1 != 0;
    if !has_twist(f) {
        return if yields {
            f.vertbody.len() + f.edges.len()
        } else {
            0
        };
    }
    let nhinge = f.rod[0] as usize;
    6 * (nhinge + 1) + nhinge + if yields { 3 * nhinge } else { 0 }
}

/// A rod chain at qpos0 (`rodChainRefFrame`): its first edge's tangent
/// and director in the frame of its first body, every edge's (the first's
/// alone unless propagated) in the world, and the hinges' curvatures in
/// those frames.
struct RefFrame {
    t_loc: V3,
    u_loc: V3,
    t_ref: Vec<V3>,
    u_ref: Vec<V3>,
    om0: Vec<f64>,
}

fn ref_frame(
    m: &Model,
    fi: usize,
    v_chain: &[usize],
    propagate: bool,
    curvatures: bool,
) -> Option<RefFrame> {
    let f = &m.flexes[fi];
    let b = &f.rod;
    let nhinge = v_chain.len() - 2;
    let nedge = nhinge + 1;
    let nvert_ref = if propagate { nhinge + 2 } else { 2 };
    let (_, q0_b0) = body_pose0(m, f.vertbody[v_chain[0]]);
    let r0_0 = quat_to_mat(q0_b0);
    let xpos0: Vec<V3> = (0..nvert_ref)
        .map(|k| vert_pos0(m, fi, v_chain[k]))
        .collect();
    let mut frame_loc = [0.0; 9];
    let e0_ref = sub(xpos0[1], xpos0[0]);
    let mut t_loc = mat_t_vec(&r0_0, e0_ref);
    if normalize(&mut t_loc) < MINVAL {
        return None;
    }
    frame_loc[..3].copy_from_slice(&t_loc);
    make_frame(&mut frame_loc);
    let psi0: f64 = if b[1 + 9] < 0.0 {
        0.5 * std::f64::consts::PI
    } else {
        0.0
    };
    let (c0, s0) = (psi0.cos(), psi0.sin());
    let (mut u_loc, mut v_loc) = ([0.0; 3], [0.0; 3]);
    for c in 0..3 {
        u_loc[c] = c0 * frame_loc[3 + c] + s0 * frame_loc[6 + c];
        v_loc[c] = -s0 * frame_loc[3 + c] + c0 * frame_loc[6 + c];
    }
    let t_loc = [frame_loc[0], frame_loc[1], frame_loc[2]];
    let mut t_ref = vec![[0.0; 3]; nedge];
    let mut u_ref = vec![[0.0; 3]; nedge];
    let mut om0 = vec![0.0; 2 * nhinge];
    let mut t_cur = mat_vec(&r0_0, t_loc);
    let mut u_cur = mat_vec(&r0_0, u_loc);
    let mut v_cur = mat_vec(&r0_0, v_loc);
    t_ref[0] = t_cur;
    u_ref[0] = u_cur;
    for h in 0..if propagate { nhinge } else { 0 } {
        if curvatures && b[1 + HINGE * h + 6] > 0.0 {
            if let Some((kb_ref, _)) = hinge(xpos0[h], xpos0[h + 1], xpos0[h + 2]) {
                om0[2 * h] = dot(kb_ref, u_cur);
                om0[2 * h + 1] = dot(kb_ref, v_cur);
            }
        }
        let mut t_nxt = sub(xpos0[h + 2], xpos0[h + 1]);
        if normalize(&mut t_nxt) < MINVAL {
            return None;
        }
        let (u_nxt, v_nxt) = parallel_transport(t_cur, t_nxt, u_cur)?;
        t_cur = t_nxt;
        u_cur = u_nxt;
        v_cur = v_nxt;
        t_ref[h + 1] = t_cur;
        u_ref[h + 1] = u_cur;
    }
    Some(RefFrame {
        t_loc,
        u_loc,
        t_ref,
        u_ref,
        om0,
    })
}

/// What `rodChain` gives besides the forces.
#[derive(Default)]
pub struct ChainOut {
    pub energy: f64,
    /// Each hinge's stiffness and damping weights in kb space (`Wk_out`,
    /// `Wd_out`).
    pub wk: Vec<[f64; 9]>,
    pub wd: Vec<[f64; 9]>,
    /// The bending stiffness of each edge's twist angle (`ktheta_out`).
    pub ktheta: Vec<f64>,
    /// The updated frames and reference twists (`state_out`).
    pub state: Vec<f64>,
}

/// `rodChain`: a DER chain of single hinges with time-parallel reference
/// directors and per-edge twist hinges. `frc` takes the vertex forces (3
/// per flex vertex), `qfrc` the twist hinges' and clamped bodies'
/// generalized forces. None when the rod is not handled; nothing is
/// written then.
#[allow(clippy::too_many_arguments)]
pub fn chain(
    m: &Model,
    d: &Data,
    fi: usize,
    want_energy: bool,
    mut frc: Option<&mut [f64]>,
    mut qfrc: Option<&mut [f64]>,
    want_wd: bool,
    want_state: bool,
    (want_wk, want_ktheta): (bool, bool),
) -> Option<ChainOut> {
    let f = &m.flexes[fi];
    if f.rod.is_empty() {
        return None;
    }
    let b = &f.rod;
    let nhinge = b[0] as usize;
    if nhinge == 0 {
        return None;
    }
    let (mut any_aniso, mut any_kb0, mut any_twist_jnt) = (false, false, false);
    for h in 0..nhinge {
        let hinge = &b[1 + HINGE * h..];
        if hinge[3] >= 0.0 {
            return None;
        }
        if h > 0 {
            let prev = &b[1 + HINGE * (h - 1)..];
            if hinge[0] as i64 != prev[1] as i64 || hinge[1] as i64 != prev[2] as i64 {
                return None;
            }
        }
        if hinge[5] != 0.0 || hinge[9] != 0.0 {
            any_aniso = true;
        }
        if hinge[6] > 0.0 {
            any_kb0 = true;
        }
        if hinge[7] >= 0.0 {
            any_twist_jnt = true;
        }
    }
    // Closed loops are not the open-chain solver's.
    let last_hinge = &b[1 + HINGE * (nhinge - 1)..];
    if last_hinge[1] as i64 == b[1] as i64 || last_hinge[2] as i64 == b[1] as i64 {
        return None;
    }
    let twisting = has_twist(f);
    if !twisting {
        return None;
    }
    if !any_aniso && !any_twist_jnt {
        return None;
    }

    let nedge = nhinge + 1;
    let xpos = &d.flexvert_xpos[fi];
    let b0 = f.vertbody[b[1] as usize];
    let b1 = f.vertbody[b[2] as usize];
    let root_clamped = b0 == b1;
    let tail_clamped = tail_clamped(f);
    let b_t = f.vertbody[last_hinge[2] as usize];

    let need_j = frc.is_some() || want_wd || want_wk;
    let need_eval =
        want_energy || frc.is_some() || qfrc.is_some() || want_wd || want_wk || want_ktheta;
    let need_dpsi = want_energy || frc.is_some() || qfrc.is_some() || want_state;
    let need_ref_chain = (need_eval && any_kb0) || tail_clamped;

    let v_chain: Vec<usize> = (0..nhinge + 2).map(|k| chain_vert(b, nhinge, k)).collect();

    // The reference Bishop frame and curvatures om0 along the reference
    // edges, in qpos0 coordinates.
    let RefFrame {
        t_loc,
        u_loc,
        t_ref,
        u_ref,
        om0,
    } = ref_frame(m, fi, &v_chain, need_ref_chain, need_eval)?;
    let t0_ref = mat_vec(&d.xmat[b0], t_loc);
    let u0_ref = mat_vec(&d.xmat[b0], u_loc);

    // A clamped tail: the last edge's reference frame turns with its
    // body, like the root's.
    let (mut t_t_ref, mut u_t_ref) = ([0.0; 3], [0.0; 3]);
    if tail_clamped {
        let r_rel = tail_turn(m, d, b_t);
        t_t_ref = mat_vec(&r_rel, t_ref[nhinge]);
        u_t_ref = mat_vec(&r_rel, u_ref[nhinge]);
    }

    // The deformed edges.
    let mut t_edge = vec![[0.0; 3]; nedge];
    let mut l_edge = vec![0.0; nedge];
    for e in 0..nedge {
        t_edge[e] = sub(xpos[v_chain[e + 1]], xpos[v_chain[e]]);
        l_edge[e] = normalize(&mut t_edge[e]);
        if l_edge[e] < MINVAL {
            return None;
        }
    }

    let state: Option<&[f64]> =
        (twisting && !d.rod_state[fi].is_empty()).then(|| d.rod_state[fi].as_slice());
    // Each edge's reference director: its state carried to the current
    // tangent, the clamped ends following their bodies; an edge without
    // state takes the previous edge's director carried along the rod, a
    // free first edge its qpos0 reference. Those are frozen like a state
    // (t_prev = t_edge).
    let mut t_prev = vec![[0.0; 3]; nedge];
    let mut u_edge = vec![[0.0; 3]; nedge];
    let mut v_edge = vec![[0.0; 3]; nedge];
    let mut anchored = vec![false; nedge];
    for e in 0..nedge {
        let te = t_edge[e];
        if (e == 0 && root_clamped) || (e == nhinge && tail_clamped) {
            let (tc, uc) = if e != 0 {
                (t_t_ref, u_t_ref)
            } else {
                (t0_ref, u0_ref)
            };
            t_prev[e] = tc;
            anchored[e] = true;
            let (u, v) = parallel_transport(tc, te, uc)?;
            u_edge[e] = u;
            v_edge[e] = v;
            continue;
        }
        if let Some((ts, us)) = state.and_then(|s| edge_state(s, e)) {
            if let Some((u, v)) = parallel_transport(ts, te, us) {
                u_edge[e] = u;
                v_edge[e] = v;
                t_prev[e] = ts;
                anchored[e] = true;
                continue;
            }
        }
        anchored[e] = false;
        t_prev[e] = te;
        let got = if e > 0 {
            parallel_transport(t_edge[e - 1], te, u_edge[e - 1])
        } else {
            parallel_transport(t_ref[0], te, u_ref[0])
        };
        let (u, v) = got.unwrap_or_else(|| any_normal(te));
        u_edge[e] = u;
        v_edge[e] = v;
    }

    // Each hinge's reference twist: the roll of edge h+1's director
    // against edge h's carried across the hinge, unwrapped by the last
    // step's value when both edges carry state.
    let mut dpsi = vec![0.0; nhinge];
    if need_dpsi {
        for h in 0..nhinge {
            let (u_trans, v_trans) = parallel_transport(t_edge[h], t_edge[h + 1], u_edge[h])?;
            dpsi[h] = dot(u_edge[h + 1], v_trans).atan2(dot(u_edge[h + 1], u_trans));
            if let Some(s) = state {
                if anchored[h] && anchored[h + 1] {
                    let pi = std::f64::consts::PI;
                    let jump = dpsi[h] - s[6 * nedge + h];
                    dpsi[h] -= 2.0 * pi * (jump / (2.0 * pi)).round();
                }
            }
        }
    }
    let mut out = ChainOut::default();
    if want_state {
        out.state = vec![0.0; 6 * nedge + nhinge];
        for e in 0..nedge {
            out.state[6 * e..6 * e + 3].copy_from_slice(&t_edge[e]);
            out.state[6 * e + 3..6 * e + 6].copy_from_slice(&u_edge[e]);
        }
        out.state[6 * nedge..].copy_from_slice(&dpsi);
    }
    if !need_eval {
        return Some(out);
    }

    let twist_jnt: Vec<Option<usize>> = (0..nedge)
        .map(|e| edge_twist_jnt(b, nhinge, root_clamped, e))
        .collect();
    let theta: Vec<f64> = twist_jnt
        .iter()
        .map(|j| match j {
            Some(j) => d.qpos[m.joints[*j].qposadr] - m.qpos0[m.joints[*j].qposadr],
            None => 0.0,
        })
        .collect();

    // The hinges' curvature binormals and Jacobians: the last way out,
    // so a rod that falls back leaves no partial forces.
    let mut kb_all = vec![[0.0; 3]; nhinge];
    let mut j_all = vec![[0.0; 27]; if need_j { nhinge } else { 0 }];
    for h in 0..nhinge {
        let (kb, j) = hinge(xpos[v_chain[h]], xpos[v_chain[h + 1]], xpos[v_chain[h + 2]])?;
        kb_all[h] = kb;
        if need_j {
            j_all[h] = j;
        }
    }

    // dE/dtheta_e: also the energy's sensitivity to a roll of edge e's
    // reference director.
    let mut grad_theta = vec![0.0; nedge];
    let mut g_edge = vec![[0.0; 3]; nedge];
    let mut energy = 0.0;
    if want_wd {
        out.wd = vec![[0.0; 9]; nhinge];
    }
    if want_wk {
        out.wk = vec![[0.0; 9]; nhinge];
    }
    if want_ktheta {
        out.ktheta = vec![0.0; nedge];
    }
    // What has yielded of each hinge's rest.
    let bend_plastic = state
        .filter(|_| f.plastic_mode & 1 != 0)
        .map(|s| &s[6 * nedge + nhinge..]);
    for h in 0..nhinge {
        let hg = &b[1 + HINGE * h..];
        let (k1, k2, kt) = (hg[4], hg[4] + hg[5], hg[8]);
        let kd1 = if want_wd { (k1 * k2).sqrt() } else { 0.0 };
        let w1_0 = om0[2 * h] + bend_plastic.map_or(0.0, |p| p[3 * h]);
        let w2_0 = om0[2 * h + 1] + bend_plastic.map_or(0.0, |p| p[3 * h + 1]);
        let mut g_kb = [0.0; 3];
        let mut wd_h = [0.0; 9];
        for side in 0..2 {
            let e = h + side;
            let (ue, ve) = (u_edge[e], v_edge[e]);
            let om_e0 = dot(kb_all[h], ue);
            let om_e1 = dot(kb_all[h], ve);
            let (ce, se) = (theta[e].cos(), theta[e].sin());
            let (mut m1, mut m2) = ([0.0; 3], [0.0; 3]);
            for c in 0..3 {
                m1[c] = ce * ue[c] + se * ve[c];
                m2[c] = -se * ue[c] + ce * ve[c];
            }
            let w1 = ce * om_e0 + se * om_e1;
            let w2 = -se * om_e0 + ce * om_e1;
            let (dw1, dw2) = (w1 - w1_0, w2 - w2_0);
            energy += (k1 * dw1 * dw1 + k2 * dw2 * dw2) / 2.0;
            if frc.is_some() {
                for c in 0..3 {
                    g_kb[c] += k1 * dw1 * m1[c] + k2 * dw2 * m2[c];
                }
            }
            if want_wk {
                for c in 0..3 {
                    for di in 0..3 {
                        out.wk[h][3 * c + di] += k1 * m1[c] * m1[di] + k2 * m2[c] * m2[di];
                    }
                }
            }
            if want_wd {
                for c in 0..3 {
                    for di in 0..3 {
                        wd_h[3 * c + di] += kd1 * m1[c] * m1[di] + k2 * m2[c] * m2[di];
                    }
                }
            }
            let de_dtheta = k1 * dw1 * w2 - k2 * dw2 * w1;
            grad_theta[e] += de_dtheta;
            // The exact second derivative, clamped to be semidefinite by side.
            if want_ktheta && (any_aniso || any_kb0 || bend_plastic.is_some()) {
                let kth = k1 * (w2 * w2 - dw1 * w1) + k2 * (w1 * w1 - dw2 * w2);
                out.ktheta[e] += kth.max(0.0);
            }
        }
        if need_dpsi {
            let dtheta_p = bend_plastic.map_or(0.0, |p| p[3 * h + 2]);
            let dtheta = theta[h + 1] - theta[h] + dpsi[h] - dtheta_p;
            energy += kt * dtheta * dtheta;
            let tau_h = 2.0 * kt * dtheta;
            grad_theta[h] -= tau_h;
            grad_theta[h + 1] += tau_h;
            if frc.is_some() {
                g_edge[h] = add_scl(g_edge[h], kb_all[h], tau_h / (2.0 * l_edge[h]));
                g_edge[h + 1] = add_scl(g_edge[h + 1], kb_all[h], tau_h / (2.0 * l_edge[h + 1]));
            }
        }
        if want_wd {
            let r = norm(kb_all[h]);
            if r < MINVAL {
                out.wd[h] = wd_h;
            } else {
                let n = [kb_all[h][0] / r, kb_all[h][1] / r, kb_all[h][2] / r];
                let wn = mat_vec(&wd_h, n);
                let keff2 = dot(n, wn);
                for ri in 0..3 {
                    for ci in 0..3 {
                        out.wd[h][3 * ri + ci] = keff2 * n[ri] * n[ci];
                    }
                }
            }
        }
        if let Some(frc) = frc.as_deref_mut() {
            let j = &j_all[h];
            for i in 0..3 {
                for c in 0..3 {
                    for r in 0..3 {
                        frc[3 * v_chain[h + i] + c] -= j[9 * r + 3 * i + c] * g_kb[r];
                    }
                }
            }
        }
    }

    if let Some(q) = qfrc.as_deref_mut() {
        for e in 0..nedge {
            if let Some(j) = twist_jnt[e] {
                q[m.joints[j].dofadr] -= grad_theta[e];
            }
        }
    }

    if let Some(frc) = frc.as_deref_mut() {
        for e in 0..nedge {
            if grad_theta[e] != 0.0 {
                let cross_e = cross(t_prev[e], t_edge[e]);
                let denom_e = l_edge[e] * (1.0 + dot(t_prev[e], t_edge[e]));
                if denom_e >= MINVAL {
                    g_edge[e] = add_scl(g_edge[e], cross_e, -grad_theta[e] / denom_e);
                }
            }
            for c in 0..3 {
                frc[3 * v_chain[e] + c] += g_edge[e][c];
            }
            for c in 0..3 {
                frc[3 * v_chain[e + 1] + c] -= g_edge[e][c];
            }
        }
    }

    // The reaction torque on the clamped ends' bodies: their rotation
    // rolls the end frame by (t_ref + t_edge) / (1 + t_ref·t_edge) per
    // unit rotation vector.
    if let Some(q) = qfrc.as_deref_mut() {
        for end in 0..2 {
            let e = if end == 1 { nhinge } else { 0 };
            let clamped = if end == 1 { tail_clamped } else { root_clamped };
            if !clamped || grad_theta[e] == 0.0 {
                continue;
            }
            let tc = if end == 1 { t_t_ref } else { t0_ref };
            let d0 = 1.0 + dot(tc, t_edge[e]);
            if d0 >= MINVAL {
                let sum0 = add(tc, t_edge[e]);
                let tau_b = scl(sum0, -grad_theta[e] / d0);
                body_torque(m, d, if end == 1 { b_t } else { b0 }, tau_b, q);
            }
        }
    }
    out.energy = energy;
    Some(out)
}

/// `rodChainWeights`: the stiffness and damping weights of a chain's hinges,
/// each where asked for; none when the rod is not such a chain.
pub fn chain_weights(
    m: &Model,
    d: &Data,
    fi: usize,
    want_wk: bool,
    want_wd: bool,
) -> Option<(Vec<[f64; 9]>, Vec<[f64; 9]>)> {
    chain(
        m,
        d,
        fi,
        false,
        None,
        None,
        want_wd,
        false,
        (want_wk, false),
    )
    .map(|o| (o.wk, o.wd))
}

/// A torque on a body as generalized forces, down its welded body's dof
/// chain by the dofs' angular axes (the loops over `dof_parentid` in
/// `rodChain` and `mj_flexPassiveBend1D`). A body without dofs of its own
/// starts no chain, as MuJoCo's `body_dofadr` of -1 makes it.
fn body_torque(m: &Model, d: &Data, body: usize, tau: V3, q: &mut [f64]) {
    let bw = m.bodies[body].weldid;
    if m.bodies[bw].dofnum == 0 {
        return;
    }
    let mut i = Some(m.bodies[bw].dofadr + m.bodies[bw].dofnum - 1);
    while let Some(k) = i {
        let ax = [d.cdof[k][0], d.cdof[k][1], d.cdof[k][2]];
        q[k] += dot(ax, tau);
        i = m.dofs[k].parent;
    }
}

/// `flexPointMap` over a flex's vertices (`mj_flexGather`): a generalized
/// vector as each vertex's world velocity.
pub fn gather(m: &Model, d: &Data, fi: usize, vec: &[f64]) -> Vec<V3> {
    let f = &m.flexes[fi];
    let mut res = vec![[0.0; 3]; f.vertbody.len()];
    for v in 0..f.vertbody.len() {
        let body = m.bodies[f.vertbody[v]].weldid;
        let (da, dn) = (m.bodies[body].dofadr, m.bodies[body].dofnum);
        if dn == 0 {
            continue;
        }
        if m.body_simple[body] == 2 {
            for j in 0..dn {
                let c = &d.cdof[da + j];
                res[v] = add_scl(res[v], [c[3], c[4], c[5]], vec[da + j]);
            }
            continue;
        }
        let offset = sub(d.flexvert_xpos[fi][v], d.subtree_com[m.bodies[body].rootid]);
        let mut i = Some(da + dn - 1);
        while let Some(k) = i {
            let c = &d.cdof[k];
            let column = add(cross([c[0], c[1], c[2]], offset), [c[3], c[4], c[5]]);
            res[v] = add_scl(res[v], column, vec[k]);
            i = m.dofs[k].parent;
        }
    }
    res
}

/// `mj_flexScatter`: world forces on the vertices (3 each) added to a
/// generalized vector, pin reactions included.
pub fn scatter(m: &Model, d: &Data, fi: usize, res: &mut [f64], vec: &[f64], scale: f64) {
    let f = &m.flexes[fi];
    for v in 0..f.vertbody.len() {
        let body = m.bodies[f.vertbody[v]].weldid;
        let (da, dn) = (m.bodies[body].dofadr, m.bodies[body].dofnum);
        if dn == 0 {
            continue;
        }
        let fv = [vec[3 * v], vec[3 * v + 1], vec[3 * v + 2]];
        if m.body_simple[body] == 2 {
            for j in 0..dn {
                let c = &d.cdof[da + j];
                res[da + j] += scale * dot([c[3], c[4], c[5]], fv);
            }
            continue;
        }
        let offset = sub(d.flexvert_xpos[fi][v], d.subtree_com[m.bodies[body].rootid]);
        let mut i = Some(da + dn - 1);
        while let Some(k) = i {
            let c = &d.cdof[k];
            let column = add(cross([c[0], c[1], c[2]], offset), [c[3], c[4], c[5]]);
            res[k] += scale * dot(column, fv);
            i = m.dofs[k].parent;
        }
    }
}

/// `J·vel` of a hinge: its curvature binormal's rate from its three
/// vertices' velocities.
fn hinge_rate(j: &[f64; 27], vvel: &[V3], v: [usize; 3]) -> V3 {
    let mut udot = [0.0; 3];
    for r in 0..3 {
        for i in 0..3 {
            udot[r] += dot(
                [j[9 * r + 3 * i], j[9 * r + 3 * i + 1], j[9 * r + 3 * i + 2]],
                vvel[v[i]],
            );
        }
    }
    udot
}

/// `mj_flexPassiveBend1D`: a rod's bending and twisting forces, and their
/// Rayleigh damping, restricted so that rigid rotations are not damped.
pub fn passive(m: &Model, d: &mut Data, fi: usize, spring: bool, damper: bool) {
    let f = &m.flexes[fi];
    if f.rod.is_empty() {
        return;
    }
    let damp = if damper { f.damping } else { 0.0 };
    let damper = damp != 0.0;
    if !spring && !damper {
        return;
    }
    let b = &f.rod;
    let nhinge = b[0] as usize;
    let nvert = f.vertbody.len();
    let vvel = if damper {
        gather(m, d, fi, &d.qvel)
    } else {
        Vec::new()
    };
    let mut frc = vec![0.0; 3 * nvert];
    let mut dmp = vec![0.0; 3 * nvert];
    let mut qspring = std::mem::take(&mut d.qfrc_spring);
    let mut qdamper = std::mem::take(&mut d.qfrc_damper);
    // The discrete integrator's metric takes the twist angles' stiffness.
    let want_ktheta = spring && d.efm.is_some() && super::efm::couplings(m);
    let done = chain(
        m,
        d,
        fi,
        false,
        if spring { Some(&mut frc) } else { None },
        if spring { Some(&mut qspring) } else { None },
        damper,
        false,
        (false, want_ktheta),
    );
    if let Some(out) = done {
        if want_ktheta {
            for (e, k) in out.ktheta.iter().enumerate() {
                let Some(ji) = chain_twist_jnt(m, fi, e) else {
                    continue;
                };
                let j = &m.joints[ji];
                let kjnt = if j.stiffness != 0.0 || j.stiffness_poly != [0.0; 2] {
                    let x = d.qpos[j.qposadr] - super::tendon::joint_spring(m, d, ji)[0];
                    super::forward::x_poly_force(j.stiffness, j.stiffness_poly, x, false).max(0.0)
                } else {
                    0.0
                };
                d.efm.as_mut().unwrap().ck[j.dofadr] = m.opt.timestep * (kjnt + k);
            }
        }
        if damper {
            let xpos = &d.flexvert_xpos[fi];
            let b0 = f.vertbody[b[1] as usize];
            let b_t = f.vertbody[b[1 + HINGE * (nhinge - 1) + 2] as usize];
            let (root_clamped, tail_clamped) = (root_clamped(f), tail_clamped(f));
            for h in 0..nhinge {
                let hg = &b[1 + HINGE * h..];
                let v = [hg[0] as usize, hg[1] as usize, hg[2] as usize];
                let Some((kb, j)) = hinge(xpos[v[0]], xpos[v[1]], xpos[v[2]]) else {
                    continue;
                };
                let udot = hinge_rate(&j, &vvel, v);
                let wd = mat_vec(&out.wd[h], udot);
                for i in 0..3 {
                    for c in 0..3 {
                        for r in 0..3 {
                            dmp[3 * v[i] + c] -= j[9 * r + 3 * i + c] * wd[r];
                        }
                    }
                }
                // Torsional Rayleigh damping on the relative material
                // twist rate.
                let kt = hg[8];
                let jnt1 = chain_twist_jnt(m, fi, h + 1);
                let jnt0 = chain_twist_jnt(m, fi, h);
                if kt > 0.0 && (jnt0.is_some() || jnt1.is_some()) {
                    let e0 = sub(xpos[v[1]], xpos[v[0]]);
                    let e1 = sub(xpos[v[2]], xpos[v[1]]);
                    let (l0, l1) = (norm(e0), norm(e1));
                    if l0 >= MINVAL && l1 >= MINVAL {
                        let ang = |body: usize| [d.cvel[body][0], d.cvel[body][1], d.cvel[body][2]];
                        let root = h == 0 && root_clamped && b0 > 0;
                        let mut w0 = 0.0;
                        if let Some(j0) = jnt0 {
                            w0 = d.qvel[m.joints[j0].dofadr];
                        } else if root {
                            w0 = dot(ang(b0), e0) / l0;
                        }
                        let tail = h == nhinge - 1 && tail_clamped && b_t > 0;
                        let mut w1 = 0.0;
                        if let Some(j1) = jnt1 {
                            w1 = d.qvel[m.joints[j1].dofadr];
                        } else if tail {
                            w1 = dot(ang(b_t), e1) / l1;
                        }
                        let dv0 = sub(vvel[v[1]], vvel[v[0]]);
                        let dv1 = sub(vvel[v[2]], vvel[v[1]]);
                        let gamma_dot =
                            (w1 - w0) + dot(kb, dv0) / (2.0 * l0) + dot(kb, dv1) / (2.0 * l1);
                        let tau_unscaled = 2.0 * kt * gamma_dot;
                        let tau_d = damp * tau_unscaled;
                        if let Some(j1) = jnt1 {
                            qdamper[m.joints[j1].dofadr] -= tau_d;
                        } else if tail {
                            body_torque(m, d, b_t, scl(e1, -tau_d / l1), &mut qdamper);
                        }
                        if let Some(j0) = jnt0 {
                            qdamper[m.joints[j0].dofadr] += tau_d;
                        } else if root {
                            body_torque(m, d, b0, scl(e0, tau_d / l0), &mut qdamper);
                        }
                        for c in 0..3 {
                            dmp[3 * v[0] + c] += kb[c] * (tau_unscaled / (2.0 * l0));
                        }
                        for c in 0..3 {
                            dmp[3 * v[1] + c] +=
                                kb[c] * (-tau_unscaled / (2.0 * l0) + tau_unscaled / (2.0 * l1));
                        }
                        for c in 0..3 {
                            dmp[3 * v[2] + c] += kb[c] * (-tau_unscaled / (2.0 * l1));
                        }
                    }
                }
            }
        }
        if spring {
            scatter(m, d, fi, &mut qspring, &frc, 1.0);
        }
        if damper {
            scatter(m, d, fi, &mut qdamper, &dmp, damp);
        }
        d.qfrc_spring = qspring;
        d.qfrc_damper = qdamper;
        return;
    }

    // Not such a chain: each record on its own.
    let xpos = &d.flexvert_xpos[fi];
    let yielded = loose_state(f, d, fi);
    for h in 0..nhinge {
        let hg = &b[1 + HINGE * h..];
        if hg[3] >= 0.0 {
            let v = [
                hg[0] as usize,
                hg[1] as usize,
                hg[2] as usize,
                hg[3] as usize,
            ];
            let Some((om, j)) = pair(xpos[v[0]], xpos[v[1]], xpos[v[2]], xpos[v[3]]) else {
                continue;
            };
            let (g, wd_mat) = pair_weights(&om, hg[4], hg[5], &pair_prm(f, h, hg, yielded));
            let w = if spring { g } else { [0.0; 4] };
            let mut wd = [0.0; 4];
            if damper {
                let mut udot = [0.0; 4];
                for r in 0..4 {
                    for i in 0..4 {
                        let at = 12 * r + 3 * i;
                        udot[r] += dot([j[at], j[at + 1], j[at + 2]], vvel[v[i]]);
                    }
                }
                for r in 0..4 {
                    wd[r] = mj_dot(&wd_mat[4 * r..], &udot, 4);
                }
            }
            for i in 0..4 {
                for c in 0..3 {
                    for r in 0..4 {
                        frc[3 * v[i] + c] -= j[12 * r + 3 * i + c] * w[r];
                        dmp[3 * v[i] + c] -= j[12 * r + 3 * i + c] * wd[r];
                    }
                }
            }
            continue;
        }
        let v = [hg[0] as usize, hg[1] as usize, hg[2] as usize];
        let Some((kb, j)) = hinge(xpos[v[0]], xpos[v[1]], xpos[v[2]]) else {
            continue;
        };
        let (g, _, wd_mat) = hinge_weights(kb, hg[4], single_kb0(hg, yielded));
        let w = if spring { g } else { [0.0; 3] };
        let mut wd = [0.0; 3];
        if damper {
            wd = mat_vec(&wd_mat, hinge_rate(&j, &vvel, v));
        }
        for i in 0..3 {
            for c in 0..3 {
                for r in 0..3 {
                    frc[3 * v[i] + c] -= j[9 * r + 3 * i + c] * w[r];
                    dmp[3 * v[i] + c] -= j[9 * r + 3 * i + c] * wd[r];
                }
            }
        }
    }
    if spring {
        scatter(m, d, fi, &mut qspring, &frc, 1.0);
    }
    if damper {
        scatter(m, d, fi, &mut qdamper, &dmp, damp);
    }
    d.qfrc_spring = qspring;
    d.qfrc_damper = qdamper;
}

/// The rods' part of `advanceFinish`: once the integrator wrote the new
/// state, each twisting rod's frames and reference twists are carried to
/// this step's configuration.
pub fn advance(m: &Model, d: &mut Data) {
    for fi in 0..m.flexes.len() {
        if d.rod_state[fi].is_empty() || !has_twist(&m.flexes[fi]) {
            continue;
        }
        if let Some(out) = chain(m, d, fi, false, None, None, false, true, (false, false)) {
            d.rod_state[fi][..out.state.len()].copy_from_slice(&out.state);
        }
    }
}

/// `mj_rodPlasticReturn`: what the step just taken (`qvel`) bent and
/// twisted a rod past its yield stays in `state`, its part of
/// `mjData.plastic`.
pub fn plastic_return(m: &Model, d: &Data, fi: usize, qvel: &[f64], state: &mut [f64]) {
    let f = &m.flexes[fi];
    let b = &f.rod;
    if b.is_empty() || b[0] as i64 <= 0 {
        return;
    }
    let nhinge = b[0] as usize;
    let h_step = m.opt.timestep;
    let yield_bend = f64::max(0.0, f.exact.stressyield[1]);
    let vel = super::flex::gather(m, d, fi, qvel);
    let xpos: Vec<V3> = d.flexvert_xpos[fi]
        .iter()
        .zip(&vel)
        .map(|(x, v)| add_scl(*x, *v, h_step))
        .collect();
    let pi = std::f64::consts::PI;

    // A twisting chain: bending and torsion together, returned radially to
    // the von Mises surface at the section's outer fibre.
    if has_twist(f) {
        let (c1, c2, ct) = match box_size(f) {
            Some([a, bh]) => {
                if bh <= MINVAL {
                    return;
                }
                let arg = 0.5 * pi * a / bh;
                let ex = (-arg).exp();
                let sech = 2.0 * ex / (1.0 + ex * ex);
                (bh, a, 2.0 * bh * (1.0 - (8.0 / (pi * pi)) * sech))
            }
            None => (f.radius, f.radius, f.radius),
        };
        if c1 <= MINVAL {
            return;
        }
        let nedge = nhinge + 1;
        let v_chain: Vec<usize> = (0..nhinge + 2).map(|k| chain_vert(b, nhinge, k)).collect();
        let (root_clamped, tail_clamped) = (root_clamped(f), tail_clamped(f));
        let (b0, b_t) = (f.vertbody[v_chain[0]], f.vertbody[v_chain[nhinge + 1]]);
        let mut t_next = vec![[0.0; 3]; nedge];
        let mut u_next = vec![[0.0; 3]; nedge];
        let mut v_next = vec![[0.0; 3]; nedge];
        let mut l_next = vec![0.0; nedge];
        let mut theta = vec![0.0; nedge];
        for e in 0..nedge {
            t_next[e] = sub(xpos[v_chain[e + 1]], xpos[v_chain[e]]);
            l_next[e] = normalize(&mut t_next[e]);
            if l_next[e] < MINVAL {
                return;
            }
            let Some((ts, us)) = edge_state(state, e) else {
                return;
            };
            let Some((u, v)) = parallel_transport(ts, t_next[e], us) else {
                return;
            };
            u_next[e] = u;
            v_next[e] = v;
            if let Some(j) = edge_twist_jnt(b, nhinge, root_clamped, e) {
                let q = m.joints[j].qposadr;
                theta[e] = d.qpos[q] - m.qpos0[q];
            } else if (e == 0 && root_clamped) || (e == nhinge && tail_clamped) {
                let body = &m.bodies[m.bodies[if e != 0 { b_t } else { b0 }].weldid];
                let mut omega = [0.0; 3];
                let mut i = (body.dofnum > 0).then(|| body.dofadr + body.dofnum - 1);
                while let Some(k) = i {
                    let c = &d.cdof[k];
                    omega = add_scl(omega, [c[0], c[1], c[2]], qvel[k]);
                    i = m.dofs[k].parent;
                }
                theta[e] = h_step * dot(omega, ts);
            }
        }
        // The rest curvatures, along the reference chain.
        let mut om0 = vec![0.0; 2 * nhinge];
        if (0..nhinge).any(|h| b[1 + HINGE * h + 6] > 0.0) {
            match ref_frame(m, fi, &v_chain, true, true) {
                Some(r) => om0 = r.om0,
                None => return,
            }
        }
        let (frames, bend_plastic) = state.split_at_mut(6 * nedge + nhinge);
        let psi_state = &frames[6 * nedge..];
        let inv_sqrt3 = 1.0 / 3.0f64.sqrt();
        for h in 0..nhinge {
            let Some((kb, _)) = hinge(xpos[v_chain[h]], xpos[v_chain[h + 1]], xpos[v_chain[h + 2]])
            else {
                continue;
            };
            let Some((u_trans, v_trans)) = parallel_transport(t_next[h], t_next[h + 1], u_next[h])
            else {
                continue;
            };
            let mut dpsi = dot(u_next[h + 1], v_trans).atan2(dot(u_next[h + 1], u_trans));
            dpsi -= 2.0 * pi * ((dpsi - psi_state[h]) / (2.0 * pi)).round();
            let (mut w1_sum, mut w2_sum) = (0.0, 0.0);
            for e in h..h + 2 {
                let om_e0 = dot(kb, u_next[e]);
                let om_e1 = dot(kb, v_next[e]);
                let (ce, se) = (theta[e].cos(), theta[e].sin());
                w1_sum += ce * om_e0 + se * om_e1;
                w2_sum += -se * om_e0 + ce * om_e1;
            }
            let bp = &mut bend_plastic[3 * h..3 * h + 3];
            let dw1 = 0.5 * w1_sum - (om0[2 * h] + bp[0]);
            let dw2 = 0.5 * w2_sum - (om0[2 * h + 1] + bp[1]);
            let kt = b[1 + HINGE * h + 8];
            let dtheta = if kt > 0.0 {
                (theta[h + 1] - theta[h] + dpsi) - bp[2]
            } else {
                0.0
            };
            let lbar = 0.5 * (l_next[h] + l_next[h + 1]);
            let e1 = c1 * dw1 / lbar;
            let e2 = c2 * dw2 / lbar;
            let et = if kt > 0.0 {
                (ct * dtheta / lbar) * inv_sqrt3
            } else {
                0.0
            };
            let eps = (e1 * e1 + e2 * e2 + et * et).sqrt();
            if eps > yield_bend {
                let scale = 1.0 - yield_bend / eps;
                bp[0] += scale * dw1;
                bp[1] += scale * dw2;
                if kt > 0.0 {
                    bp[2] += scale * dtheta;
                }
            }
        }
        return;
    }

    // Any other rod: each hinge's curvature, and a pair's torsion, by itself.
    let r = f.radius;
    if r <= MINVAL {
        return;
    }
    let (curv, tors) = state.split_at_mut(f.vertbody.len());
    let dist = |a: usize, b: usize| norm(sub(xpos[a], xpos[b]));
    // The offset of a hinge of curvature `kb` and reference `kb0`.
    let bent = |p: &mut f64, kb: f64, kb0: f64, lbar: f64| {
        let dkb = kb - f64::max(0.0, kb0 + *p);
        let y = yield_bend * lbar / r;
        if dkb > y {
            *p = (kb - y) - kb0;
        } else if dkb < -y {
            *p = f64::max(0.0, kb + y) - kb0;
        }
    };
    for h in 0..nhinge {
        let hg = &b[1 + HINGE * h..];
        let v = [hg[0] as usize, hg[1] as usize, hg[2] as usize];
        if hg[3] < 0.0 {
            let Some((kb, _)) = hinge(xpos[v[0]], xpos[v[1]], xpos[v[2]]) else {
                continue;
            };
            let lbar = 0.5 * (dist(v[1], v[0]) + dist(v[2], v[1]));
            if lbar > MINVAL {
                bent(&mut curv[v[1]], norm(kb), hg[6], lbar);
            }
            continue;
        }
        let v3 = hg[3] as usize;
        let Some((om, _)) = pair(xpos[v[0]], xpos[v[1]], xpos[v[2]], xpos[v3]) else {
            continue;
        };
        let (l0, l1, l2) = (dist(v[1], v[0]), dist(v[2], v[1]), dist(v3, v[2]));
        let ra = (om[0] * om[0] + om[1] * om[1]).sqrt();
        let rb = (om[2] * om[2] + om[3] * om[3]).sqrt();
        let lbar = 0.5 * (l0 + l1);
        if lbar > MINVAL {
            bent(&mut curv[v[1]], ra, hg[6], lbar);
        }
        let lbar = 0.5 * (l1 + l2);
        if lbar > MINVAL {
            bent(&mut curv[v[2]], rb, hg[7], lbar);
        }
        let (tc, ts) = (hg[8], hg[9]);
        let kt = (tc * tc + ts * ts).sqrt();
        if kt > MINVAL && l1 > MINVAL && ra > MINVAL && rb > MINVAL && h < f.edges.len() {
            let dphi = (om[0] * om[3] - om[1] * om[2]).atan2(om[0] * om[2] + om[1] * om[3]);
            let d_el = super::flex::wrap_angle(dphi - (ts.atan2(tc) + tors[h]));
            let y = yield_bend * l1 * 3.0f64.sqrt() / r;
            if d_el > y {
                tors[h] = super::flex::wrap_angle(tors[h] + d_el - y);
            } else if d_el < -y {
                tors[h] = super::flex::wrap_angle(tors[h] + d_el + y);
            }
        }
    }
}

/// `rodChainVert`: vertex k of a rod's chain.
fn chain_vert(b: &[f64], nhinge: usize, k: usize) -> usize {
    if k < nhinge {
        return b[1 + HINGE * k] as usize;
    }
    b[1 + HINGE * (nhinge - 1) + 1 + (k - nhinge)] as usize
}

/// `rodEdgeState`: edge e's tangent and director as the last step left
/// them, none while still zero.
fn edge_state(s: &[f64], e: usize) -> Option<(V3, V3)> {
    let s = s.get(6 * e..6 * e + 6)?;
    let (t, u) = ([s[0], s[1], s[2]], [s[3], s[4], s[5]]);
    (dot(t, t) > 0.25 && dot(u, u) > 0.25).then_some((t, u))
}

/// `rodEdgeDirector`: the current tangent t and reference director (u, v)
/// of chain edge c by the rule of [`chain`]: back to the nearest edge whose
/// director does not depend on the one before it (a clamped end, an edge
/// with a state, or the first), then carried along the rod to c.
fn edge_director(m: &Model, d: &Data, fi: usize, c: usize) -> Option<(V3, V3, V3)> {
    let f = &m.flexes[fi];
    let b = &f.rod;
    let nhinge = b[0] as usize;
    let xpos = &d.flexvert_xpos[fi];
    let v_chain: Vec<usize> = (0..nhinge + 2).map(|k| chain_vert(b, nhinge, k)).collect();
    let tangent = |k: usize| {
        let mut t = sub(xpos[v_chain[k + 1]], xpos[v_chain[k]]);
        (normalize(&mut t) >= MINVAL).then_some(t)
    };
    let mut k = c;
    let (mut t, mut u, mut v);
    loop {
        t = tangent(k)?;
        if k == 0 && root_clamped(f) {
            let r = ref_frame(m, fi, &v_chain, false, false)?;
            let x = &d.xmat[f.vertbody[v_chain[0]]];
            (u, v) = parallel_transport(mat_vec(x, r.t_loc), t, mat_vec(x, r.u_loc))?;
            break;
        }
        if k == nhinge && tail_clamped(f) {
            let r = ref_frame(m, fi, &v_chain, true, false)?;
            let r_rel = tail_turn(m, d, f.vertbody[v_chain[nhinge + 1]]);
            (u, v) = parallel_transport(
                mat_vec(&r_rel, r.t_ref[nhinge]),
                t,
                mat_vec(&r_rel, r.u_ref[nhinge]),
            )?;
            break;
        }
        if let Some(uv) =
            edge_state(&d.rod_state[fi], k).and_then(|(ts, us)| parallel_transport(ts, t, us))
        {
            (u, v) = uv;
            break;
        }
        if k == 0 {
            (u, v) = ref_frame(m, fi, &v_chain, false, false)
                .and_then(|r| parallel_transport(r.t_ref[0], t, r.u_ref[0]))
                .unwrap_or_else(|| any_normal(t));
            break;
        }
        k -= 1;
    }
    for e in k + 1..=c {
        let te = tangent(e)?;
        (u, v) = parallel_transport(t, te, u).unwrap_or_else(|| any_normal(te));
        t = te;
    }
    Some((t, u, v))
}

/// A body's turn since qpos0, `xmat · R0'`.
fn tail_turn(m: &Model, d: &Data, body: usize) -> M3 {
    let (_, q_t) = body_pose0(m, body);
    let r0_t = quat_to_mat(q_t);
    let x = &d.xmat[body];
    let mut r_rel = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r_rel[3 * i + j] = x[3 * i] * r0_t[3 * j]
                + x[3 * i + 1] * r0_t[3 * j + 1]
                + x[3 * i + 2] * r0_t[3 * j + 2];
        }
    }
    r_rel
}

/// The chain edge that element e is, and whether the two run the same way
/// (1) or opposite ways (-1).
fn elem_edge(f: &super::flex::Flex, e: usize) -> Option<(usize, f64)> {
    let b = &f.rod;
    let nhinge = b[0] as usize;
    let (v0, v1) = (f.elem[2 * e], f.elem[2 * e + 1]);
    std::iter::once(e)
        .chain(0..=nhinge)
        .filter(|&k| k <= nhinge)
        .find_map(|k| {
            let (c0, c1) = (chain_vert(b, nhinge, k), chain_vert(b, nhinge, k + 1));
            if c0 == v0 && c1 == v1 {
                Some((k, 1.0))
            } else if c0 == v1 && c1 == v0 {
                Some((k, -1.0))
            } else {
                None
            }
        })
}

/// `mj_rodEdgeTwistJnt`: the twist hinge of element e, and whether it runs
/// with the chain (1) or against it (-1).
pub fn edge_twist(m: &Model, fi: usize, e: usize) -> Option<(usize, f64)> {
    let f = &m.flexes[fi];
    if f.dim != 1 || f.rod.is_empty() || f.rod[0] <= 0.0 {
        return None;
    }
    let (c, sgn) = elem_edge(f, e)?;
    Some((chain_twist_jnt(m, fi, c)?, sgn))
}

/// `mj_rodBoxElem`: the box that element e of a box-section rod is in
/// contacts, its centre, its axes `[m1, m2, t]` and half-sizes
/// `(a, b, L/2)`.
pub fn box_elem(m: &Model, d: &Data, fi: usize, e: usize) -> Option<(V3, M3, V3)> {
    let f = &m.flexes[fi];
    let [sa, sb] = box_size(f)?;
    let b = &f.rod;
    let nhinge = b[0] as usize;
    let last = &b[1 + HINGE * (nhinge - 1)..];
    if last[1] as i64 == b[1] as i64 || last[2] as i64 == b[1] as i64 {
        return None;
    }
    let xpos = &d.flexvert_xpos[fi];
    let (x0, x1) = (xpos[f.elem[2 * e]], xpos[f.elem[2 * e + 1]]);
    let pos = scl(add(x0, x1), 0.5);
    let size = [sa, sb, norm(sub(x0, x1)) / 2.0];
    let (c, sgn) = elem_edge(f, e)?;
    let (t, u, v) = edge_director(m, d, fi, c)?;
    let theta = edge_twist_jnt(b, nhinge, root_clamped(f), c).map_or(0.0, |j| {
        let adr = m.joints[j].qposadr;
        d.qpos[adr] - m.qpos0[adr]
    });
    let (ce, se) = (theta.cos(), theta.sin());
    let mut mat = [0.0; 9];
    for r in 0..3 {
        mat[3 * r] = ce * u[r] + se * v[r];
        mat[3 * r + 1] = sgn * (-se * u[r] + ce * v[r]);
        mat[3 * r + 2] = sgn * t[r];
    }
    Some((pos, mat, size))
}

/// `mj_rodVertElem`: an element at vertex v of a 1D flex; in a twisting
/// chain that of the edge leaving it (the last edge's at the far end).
pub fn vert_elem(f: &super::flex::Flex, v: usize) -> Option<usize> {
    if f.dim != 1 {
        return None;
    }
    let ne = f.elem.len() / 2;
    let b = &f.rod;
    if !b.is_empty() && b[0] as i64 > 0 && b[1 + 3] < 0.0 {
        let nhinge = b[0] as usize;
        let nvert = nhinge + 2;
        let k = if v < nvert && chain_vert(b, nhinge, v) == v {
            Some(v)
        } else {
            (0..nvert).find(|&j| chain_vert(b, nhinge, j) == v)
        };
        if let Some(k) = k {
            let c = k.min(nhinge);
            let (c0, c1) = (chain_vert(b, nhinge, c), chain_vert(b, nhinge, c + 1));
            let found = std::iter::once(c)
                .chain(0..ne)
                .filter(|&e| e < ne)
                .find(|&e| {
                    let ed = [f.elem[2 * e], f.elem[2 * e + 1]];
                    ed == [c0, c1] || ed == [c1, c0]
                });
            if found.is_some() {
                return found;
            }
        }
    }
    (0..ne).find(|&e| f.elem[2 * e] == v || f.elem[2 * e + 1] == v)
}

/// The element of a twisting rod that a contact side turns with, none when
/// the other side is one of its own vertices.
fn contact_elem(
    m: &Model,
    con: &super::constraint::Contact,
    side: usize,
) -> Option<(usize, usize)> {
    let fi = con.flex[side]?;
    let f = &m.flexes[fi];
    if !has_twist(f) {
        return None;
    }
    let e = con.elem[side].or_else(|| vert_elem(f, con.vert[side]?))?;
    let other = if con.flex[1 - side] == Some(fi) {
        con.vert[1 - side]
    } else {
        None
    };
    let ed = [f.elem[2 * e], f.elem[2 * e + 1]];
    (!ed.iter().any(|&v| Some(v) == other)).then_some((fi, e))
}

/// The bodies whose motion turns a contact side on a twisting rod, beside
/// those that carry it: its element's ends and twist hinge (the end of
/// `mj_contactBodyWeight`).
pub fn contact_bodies(m: &Model, con: &super::constraint::Contact, side: usize) -> Vec<usize> {
    let Some((fi, e)) = contact_elem(m, con, side) else {
        return Vec::new();
    };
    let f = &m.flexes[fi];
    let mut out = vec![f.vertbody[f.elem[2 * e]], f.vertbody[f.elem[2 * e + 1]]];
    if let Some(j) = elem_edge(f, e).and_then(|(c, _)| chain_twist_jnt(m, fi, c)) {
        out.push(m.joints[j].body);
    }
    out
}

/// `mj_rodContactJac`: what the turning of a twisting rod's element adds to
/// a contact's Jacobian difference: its roll about the tangent, and its
/// pitch and yaw with its two ends.
pub fn contact_jac(
    m: &Model,
    d: &Data,
    con: &super::constraint::Contact,
    side: usize,
    jacdifp: &mut [f64],
    jacdifr: &mut [f64],
) {
    let Some((fi, elem)) = contact_elem(m, con, side) else {
        return;
    };
    let nv = m.nv;
    let f = &m.flexes[fi];
    let edata = [f.elem[2 * elem], f.elem[2 * elem + 1]];
    let (x0, x1) = (d.flexvert_xpos[fi][edata[0]], d.flexvert_xpos[fi][edata[1]]);
    let mut t = sub(x1, x0);
    let le = normalize(&mut t);
    if le < MINVAL {
        return;
    }
    let (w0, w1);
    let mut dvec;
    if let Some(v) = con.vert[side] {
        w1 = if v == edata[1] { 1.0 } else { 0.0 };
        w0 = 1.0 - w1;
        dvec = sub(con.pos, if w1 != 0.0 { x1 } else { x0 });
        let g = con.geom[1 - side];
        if g != usize::MAX && m.geoms[g].ty == GeomType::Plane {
            let nsign = if side == 1 { 1.0 } else { -1.0 };
            dvec = add_scl(
                dvec,
                [con.frame[0], con.frame[1], con.frame[2]],
                nsign * con.dist / 2.0,
            );
        }
    } else {
        let s = dot(sub(con.pos, x0), t) / le;
        w1 = if s < 0.0 {
            0.0
        } else if s > 1.0 {
            1.0
        } else {
            s
        };
        w0 = 1.0 - w1;
        let p_axis = [0, 1, 2].map(|c| w0 * x0[c] + w1 * x1[c]);
        dvec = sub(con.pos, p_axis);
    }
    let a = dot(dvec, t);
    let r_perp = add_scl(dvec, t, -a);
    let sgn = if side == 1 { 1.0 } else { -1.0 };
    let t_cross_r = cross(t, r_perp);

    // The roll about the tangent, from the edge's twist hinge.
    let edge = elem_edge(f, elem);
    if let Some((c, sgn_chain)) = edge {
        if let Some(j) = chain_twist_jnt(m, fi, c) {
            let k = m.joints[j].dofadr;
            let scale = sgn * sgn_chain;
            for r in 0..3 {
                jacdifp[r * nv + k] += scale * t_cross_r[r];
                jacdifr[r * nv + k] += scale * t[r];
            }
        }
    }

    // The element turning with its ends, and the reference director's
    // change as it is carried along.
    let bodies = [f.vertbody[edata[0]], f.vertbody[edata[1]]];
    if bodies[0] == bodies[1] {
        return;
    }
    let mut g_psi = [0.0; 3];
    if let Some((c, sgn_chain)) = edge {
        // (A director without a state is frozen at the current tangent.)
        if let Some((ts, _)) = edge_state(&d.rod_state[fi], c) {
            let t_chain = t.map(|x| sgn_chain * x);
            let cross_st = cross(ts, t_chain);
            let denom = le * (1.0 + dot(ts, t_chain));
            if denom >= MINVAL {
                g_psi = scl(cross_st, -1.0 / denom);
            }
        }
    }
    for k in 0..2 {
        let esgn = if k == 1 { 1.0 } else { -1.0 };
        let wk = if k == 1 { w1 } else { w0 };
        let xk = if k == 1 { x1 } else { x0 };
        let offset = sub(xk, d.subtree_com[m.bodies[bodies[k]].rootid]);
        let arm_k = sub(con.pos, xk);
        let bw = &m.bodies[m.bodies[bodies[k]].weldid];
        let mut da = (bw.dofnum > 0).then(|| bw.dofadr + bw.dofnum - 1);
        while let Some(i) = da {
            let cdof = &d.cdof[i];
            let rot = [cdof[0], cdof[1], cdof[2]];
            let jv = add([cdof[3], cdof[4], cdof[5]], cross(rot, offset));
            let dpsi = sgn * esgn * dot(g_psi, jv);
            // Out with the vertex body's own rotation about the vertex.
            if wk != 0.0 && (rot[0] != 0.0 || rot[1] != 0.0 || rot[2] != 0.0) {
                let rot_arm = cross(rot, arm_k);
                for r in 0..3 {
                    jacdifp[r * nv + i] -= sgn * wk * rot_arm[r];
                }
            }
            let coeff_t = -sgn * esgn * (dot(dvec, jv) / le);
            let coeff_j = sgn * esgn * (a / le);
            for r in 0..3 {
                jacdifp[r * nv + i] += coeff_t * t[r] + coeff_j * jv[r] + dpsi * t_cross_r[r];
            }
            if wk != 0.0 {
                for r in 0..3 {
                    jacdifr[r * nv + i] -= sgn * wk * rot[r];
                }
            }
            let t_cross_jv = cross(t, jv);
            let scale = sgn * esgn / le;
            for r in 0..3 {
                jacdifr[r * nv + i] += scale * t_cross_jv[r] + dpsi * t[r];
            }
            da = m.dofs[i].parent;
        }
    }
}

/// How far a 1D flex's section reaches from its vertices, which its
/// elements' boxes are grown by.
pub fn reach(f: &super::flex::Flex) -> f64 {
    box_size(f).map_or(f.radius, |s| {
        f64::max(f.radius, (s[0] * s[0] + s[1] * s[1]).sqrt())
    })
}

/// `mj_rodEnergy`: a rod's bending and twisting energy.
pub fn energy(m: &Model, d: &Data, fi: usize) -> f64 {
    let f = &m.flexes[fi];
    if f.dim != 1 || f.rod.is_empty() {
        return 0.0;
    }
    if let Some(out) = chain(m, d, fi, true, None, None, false, false, (false, false)) {
        return out.energy;
    }
    let b = &f.rod;
    let xpos = &d.flexvert_xpos[fi];
    let mut energy = 0.0;
    let yielded = loose_state(f, d, fi);
    for h in 0..b[0] as usize {
        let hg = &b[1 + HINGE * h..];
        if hg[3] >= 0.0 {
            let x = |k: usize| xpos[hg[k] as usize];
            if let Some((om, _)) = pair(x(0), x(1), x(2), x(3)) {
                energy += pair_energy(&om, hg[4], hg[5], &pair_prm(f, h, hg, yielded));
            }
            continue;
        }
        let Some((kb, _)) = hinge(
            xpos[hg[0] as usize],
            xpos[hg[1] as usize],
            xpos[hg[2] as usize],
        ) else {
            continue;
        };
        // `rodHingeEnergy`.
        let (k, kb0) = (hg[4], single_kb0(hg, yielded));
        if kb0 == 0.0 {
            energy += k * dot(kb, kb);
        } else {
            let e2 = SMOOTH * SMOOTH;
            let gam = (1.0 + e2).sqrt();
            let c = norm(kb) / kb0;
            let rho = (c * c + e2).sqrt();
            let diff = (rho - gam) * kb0;
            energy += k * diff * diff;
        }
    }
    energy
}

/// `mj_rodPairWeights`: the same energy's Hessian in om space, clamped to
/// be positive: each hinge's bending by its tangent and radius, the torsion
/// by Gauss-Newton.
fn pair_hessian(om: &[f64; 4], w0: f64, w1: f64, prm: &[f64; 4]) -> [f64; 16] {
    let [r0a, r0b, tc, ts] = *prm;
    let kt = (tc * tc + ts * ts).sqrt();
    let mut wk = [0.0; 16];
    if w0 <= 0.0 && w1 <= 0.0 && kt <= 0.0 {
        return wk;
    }
    let e2 = SMOOTH * SMOOTH;
    let gam = (1.0 + e2).sqrt();
    // Each hinge: its 2×2 bending block and the Jacobian of its smoothed
    // unit binormal.
    let side = |o: [f64; 2], r0: f64, w: f64| {
        let r = (o[0] * o[0] + o[1] * o[1]).sqrt();
        let n = if r >= MINVAL {
            [o[0] / r, o[1] / r]
        } else {
            [0.0; 2]
        };
        let c = if r0 > 0.0 { r / r0 } else { 0.0 };
        let rho2 = c * c + e2;
        let rho = rho2.sqrt();
        let s = if r0 > 0.0 { 1.0 - gam / rho } else { 1.0 };
        let alp = if r0 > 0.0 { gam / (rho * r0) } else { 0.0 };
        let sc = c * c / rho2;
        let jac = [
            alp * (1.0 - sc * n[0] * n[0]),
            -alp * sc * n[0] * n[1],
            -alp * sc * n[1] * n[0],
            alp * (1.0 - sc * n[1] * n[1]),
        ];
        let tang = if r0 > 0.0 { f64::max(0.0, s) } else { 1.0 };
        let rad = if r0 > 0.0 {
            f64::max(0.0, 1.0 - gam * e2 / (rho * rho2))
        } else {
            1.0
        };
        let mut k = [0.0; 4];
        if !(r0 > 0.0 && r < MINVAL) {
            for i in 0..2 {
                for j in 0..2 {
                    let delta = if i == j { 1.0 } else { 0.0 };
                    k[2 * i + j] = 2.0 * w * (tang * (delta - n[i] * n[j]) + rad * n[i] * n[j]);
                }
            }
        }
        (k, jac)
    };
    let (ka, ma) = side([om[0], om[1]], r0a, w0);
    let (kb, mb) = side([om[2], om[3]], r0b, w1);
    // Ma T', T = [tc, -ts; ts, tc].
    let mat = [
        ma[0] * tc - ma[1] * ts,
        ma[0] * ts + ma[1] * tc,
        ma[2] * tc - ma[3] * ts,
        ma[2] * ts + ma[3] * tc,
    ];
    for i in 0..2 {
        for j in 0..2 {
            let ma2 = ma[2 * i] * ma[j] + ma[2 * i + 1] * ma[2 + j];
            let mb2 = mb[2 * i] * mb[j] + mb[2 * i + 1] * mb[2 + j];
            let kab = -2.0 * (mat[2 * i] * mb[j] + mat[2 * i + 1] * mb[2 + j]);
            wk[4 * i + j] = ka[2 * i + j] + 2.0 * kt * ma2;
            wk[4 * (i + 2) + (j + 2)] = kb[2 * i + j] + 2.0 * kt * mb2;
            wk[4 * i + (j + 2)] = kab;
            wk[4 * (j + 2) + i] = kab;
        }
    }
    wk
}

/// A hinge pair's part in the metric (`rodHingeWeight`): its Jacobian and
/// the weight `s1·Wk + sd·Wd` there; none when it is degenerate.
pub fn pair_metric(
    f: &super::flex::Flex,
    h: usize,
    x: [V3; 4],
    yielded: Option<&[f64]>,
    (s1, sd): (f64, f64),
) -> Option<([f64; 48], [f64; 16])> {
    let (om, j) = pair(x[0], x[1], x[2], x[3])?;
    let hg = &f.rod[1 + HINGE * h..];
    let prm = pair_prm(f, h, hg, yielded);
    let wk = pair_hessian(&om, hg[4], hg[5], &prm);
    let (_, wd) = pair_weights(&om, hg[4], hg[5], &prm);
    Some((j, std::array::from_fn(|i| s1 * wk[i] + sd * wd[i])))
}

/// `ExtractOpenRodChain`: the ordered vertices of one connected open chain
/// of two edges or more; none when the edges close, branch or fall apart.
pub fn open_chain(
    nvert: usize,
    edges: &[[usize; 2]],
    preferred_start: Option<usize>,
) -> Option<Vec<usize>> {
    let nedge = edges.len();
    if nedge < 2 || nvert < 3 {
        return None;
    }
    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); nvert];
    for e in edges {
        if e[0] >= nvert || e[1] >= nvert || e[0] == e[1] {
            return None;
        }
        neighbors[e[0]].push(e[1]);
        neighbors[e[1]].push(e[0]);
    }
    let (mut end0, mut end1) = (None, None);
    for v in 0..nvert {
        if neighbors[v].len() > 2 {
            return None;
        }
        if neighbors[v].len() == 1 {
            if end0.is_none() {
                end0 = Some(v);
            } else if end1.is_none() {
                end1 = Some(v);
            } else {
                return None;
            }
        }
    }
    let (end0, end1) = (end0?, end1?);
    let start = match preferred_start {
        Some(p) if p == end0 || p == end1 => p,
        _ => end0,
    };
    let mut chain = Vec::with_capacity(nedge + 1);
    let (mut prev, mut curr) = (usize::MAX, start);
    for step in 0..=nedge {
        chain.push(curr);
        if step == nedge {
            break;
        }
        let next = *neighbors[curr].iter().find(|&&nb| nb != prev)?;
        prev = curr;
        curr = next;
    }
    Some(chain)
}

/// `ExtractOpenRodChainElem`: the same from a 1D flex's elements.
pub fn open_chain_elem(nvert: usize, elem: &[usize]) -> Option<Vec<usize>> {
    if elem.len() < 4 || elem.len() % 2 != 0 {
        return None;
    }
    let mut edges: Vec<[usize; 2]> = Vec::with_capacity(elem.len() / 2);
    for c in elem.chunks_exact(2) {
        let e = [c[0].min(c[1]), c[0].max(c[1])];
        if !edges.contains(&e) {
            edges.push(e);
        }
    }
    open_chain(nvert, &edges, Some(elem[0]))
}

/// `ComputeRodBending`: every vertex shared by exactly two edges is a hinge
/// with bending stiffness `EI / (|e_prev| + |e_next|)`; an open chain with
/// twist hinges (`der_chain`) lists its hinges in chain order. Err names
/// the vertex of a degenerate hinge.
#[allow(clippy::too_many_arguments)]
pub fn compute_bending(
    bending: &mut Vec<f64>,
    pos: &[V3],
    edges: &[[usize; 2]],
    ei1: f64,
    ei2: f64,
    gj: f64,
    psi0: f64,
    der_chain: bool,
    preferred_start: Option<usize>,
) -> Result<(), usize> {
    let nvert = pos.len();
    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); nvert];
    for e in edges {
        neighbors[e[0]].push(e[1]);
        neighbors[e[1]].push(e[0]);
    }
    let mut stiffness = vec![0.0; nvert];
    let mut dstiffness = vec![0.0; nvert];
    let mut torsion = vec![0.0; nvert];
    let mut curvature = vec![0.0; nvert];
    for v in 0..nvert {
        if neighbors[v].len() != 2 {
            continue;
        }
        let Some((kb, l0, l1)) = binormal(pos[neighbors[v][0]], pos[v], pos[neighbors[v][1]])
        else {
            return Err(v);
        };
        stiffness[v] = ei1 / (l0 + l1);
        dstiffness[v] = (ei2 - ei1) / (l0 + l1);
        torsion[v] = gj / (l0 + l1);
        let nrm = dot(kb, kb).sqrt();
        if nrm > STRAIGHT_TOL {
            curvature[v] = nrm;
        }
    }
    let record = |bending: &mut Vec<f64>, a: usize, v: usize, c: usize| {
        bending.extend_from_slice(&[
            a as f64,
            v as f64,
            c as f64,
            -1.0,
            stiffness[v],
            dstiffness[v],
            curvature[v],
            -1.0,
            torsion[v],
            psi0,
        ]);
        bending[0] += 1.0;
    };
    if der_chain {
        if let Some(chain) = open_chain(nvert, edges, preferred_start) {
            bending.clear();
            bending.push(0.0);
            for h in 0..chain.len().saturating_sub(2) {
                record(bending, chain[h], chain[h + 1], chain[h + 2]);
            }
            return Ok(());
        }
    }
    // Twistless: hinge pairs across the edges two curved hinges share,
    // each hinge's stiffness spread over its pairs.
    bending.clear();
    bending.push(0.0);
    let mut npair = vec![0usize; nvert];
    if ei1 == ei2 && psi0 == 0.0 {
        let shared = |e: &&[usize; 2]| curvature[e[0]] > 0.0 && curvature[e[1]] > 0.0;
        for e in edges.iter().filter(shared) {
            npair[e[0]] += 1;
            npair[e[1]] += 1;
        }
        for e in edges.iter().filter(shared) {
            let [v1, v2] = *e;
            let v0 = if neighbors[v1][0] == v2 {
                neighbors[v1][1]
            } else {
                neighbors[v1][0]
            };
            let v3 = if neighbors[v2][0] == v1 {
                neighbors[v2][1]
            } else {
                neighbors[v2][0]
            };
            let (Some((kb1, _, l1)), Some((kb2, _, _))) = (
                binormal(pos[v0], pos[v1], pos[v2]),
                binormal(pos[v1], pos[v2], pos[v3]),
            ) else {
                return Err(v1);
            };
            let mut t = sub(pos[v2], pos[v1]);
            normvec(&mut t);
            let (r0a, r0b) = (curvature[v1], curvature[v2]);
            let cos_dphi0 = dot(kb1, kb2) / (r0a * r0b);
            let sin_dphi0 = dot(cross(kb1, kb2), t) / (r0a * r0b);
            let kt = gj / (2.0 * l1);
            bending.extend_from_slice(&[
                v0 as f64,
                v1 as f64,
                v2 as f64,
                v3 as f64,
                stiffness[v1] / npair[v1] as f64,
                stiffness[v2] / npair[v2] as f64,
                r0a,
                r0b,
                kt * cos_dphi0,
                kt * sin_dphi0,
            ]);
            bending[0] += 1.0;
        }
    }
    // Single hinges: straight, or curved without curved neighbours.
    for v in 0..nvert {
        if neighbors[v].len() != 2 || npair[v] > 0 {
            continue;
        }
        record(bending, neighbors[v][0], v, neighbors[v][1]);
    }
    Ok(())
}

/// `RodCurvatureBinormal`: hinge (xa, xv, xb)'s curvature binormal and
/// its edges' lengths; none when degenerate.
fn binormal(xa: V3, xv: V3, xb: V3) -> Option<(V3, f64, f64)> {
    let e0 = sub(xv, xa);
    let e1 = sub(xb, xv);
    let l0 = dot(e0, e0).sqrt();
    let l1 = dot(e1, e1).sqrt();
    let denom = l0 * l1 + dot(e0, e1);
    if l0 < MINVAL || l1 < MINVAL || denom < MINVAL {
        return None;
    }
    let cr = cross(e0, e1);
    let s = 2.0 / denom;
    Some(([s * cr[0], s * cr[1], s * cr[2]], l0, l1))
}
