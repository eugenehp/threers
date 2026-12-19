//! MuJoCo's analytic velocity derivatives (`engine_derivative.c`) and the
//! implicit integrators' solves (`mj_implicitSkip`): `qDeriv`, the
//! derivative of the smooth force with respect to velocity — actuators,
//! then passive forces (fluid, damping), then, for `implicit`, minus the
//! bias forces' — on MuJoCo's sparsity (each dof's chain of ancestors and
//! descendants), each term summed in MuJoCo's order.

use super::math::*;
use super::model::*;
use super::Data;

/// `mjd_crossMotion_vel`.
fn cross_motion_vel(v: &S6) -> [f64; 36] {
    let mut d = [0.0; 36];
    d[2] = -v[1];
    d[1] = v[2];
    d[6 + 2] = v[0];
    d[6] = -v[2];
    d[12 + 1] = -v[0];
    d[12] = v[1];
    d[18 + 2] = -v[4];
    d[18 + 1] = v[5];
    d[18 + 5] = -v[1];
    d[18 + 4] = v[2];
    d[24 + 2] = v[3];
    d[24] = -v[5];
    d[24 + 5] = v[0];
    d[24 + 3] = -v[2];
    d[30 + 1] = -v[3];
    d[30] = v[4];
    d[30 + 4] = -v[0];
    d[30 + 3] = v[1];
    d
}

/// `mjd_crossForce_vel`.
fn cross_force_vel(f: &S6) -> [f64; 36] {
    let mut d = [0.0; 36];
    d[2] = -f[1];
    d[1] = f[2];
    d[5] = -f[4];
    d[4] = f[5];
    d[6 + 2] = f[0];
    d[6] = -f[2];
    d[6 + 5] = f[3];
    d[6 + 3] = -f[5];
    d[12 + 1] = -f[0];
    d[12] = f[1];
    d[12 + 4] = -f[3];
    d[12 + 3] = f[4];
    d[18 + 2] = -f[4];
    d[18 + 1] = f[5];
    d[24 + 2] = f[3];
    d[24] = -f[5];
    d[30 + 1] = -f[3];
    d[30] = f[4];
    d
}

/// `mjd_crossForce_frc`.
fn cross_force_frc(v: &S6) -> [f64; 36] {
    let mut d = [0.0; 36];
    d[1] = -v[2];
    d[2] = v[1];
    d[4] = -v[5];
    d[5] = v[4];
    d[6] = v[2];
    d[6 + 2] = -v[0];
    d[6 + 3] = v[5];
    d[6 + 5] = -v[3];
    d[12] = -v[1];
    d[12 + 1] = v[0];
    d[12 + 3] = -v[4];
    d[12 + 4] = v[3];
    d[18 + 4] = -v[2];
    d[18 + 5] = v[1];
    d[24 + 3] = v[2];
    d[24 + 5] = -v[0];
    d[30 + 3] = -v[1];
    d[30 + 4] = v[0];
    d
}

/// `mjd_mulInertVec_vel`.
fn mul_inert_vec_vel(i: &[f64; 10]) -> [f64; 36] {
    let mut d = [0.0; 36];
    d[0] = i[0];
    d[1] = i[3];
    d[2] = i[4];
    d[4] = -i[8];
    d[5] = i[7];
    d[6] = i[3];
    d[6 + 1] = i[1];
    d[6 + 2] = i[5];
    d[6 + 3] = i[8];
    d[6 + 5] = -i[6];
    d[12] = i[4];
    d[12 + 1] = i[5];
    d[12 + 2] = i[2];
    d[12 + 3] = -i[7];
    d[12 + 4] = i[6];
    d[18 + 1] = i[8];
    d[18 + 2] = -i[7];
    d[18 + 3] = i[9];
    d[24 + 2] = i[6];
    d[24] = -i[8];
    d[24 + 4] = i[9];
    d[30] = i[7];
    d[30 + 1] = -i[6];
    d[30 + 5] = i[9];
    d
}

fn transpose6(a: &[f64; 36]) -> [f64; 36] {
    let mut t = [0.0; 36];
    for r in 0..6 {
        for c in 0..6 {
            t[c * 6 + r] = a[r * 6 + c];
        }
    }
    t
}

/// `mju_mulMatMat` for `rows × 6` times `6 × 6`: each row's nonzeros
/// scale the second matrix's rows, added in order.
fn mul_rows6(a: &[f64], rows: usize, b: &[f64; 36]) -> Vec<f64> {
    let mut res = vec![0.0; rows * 6];
    for i in 0..rows {
        for k in 0..6 {
            let t = a[i * 6 + k];
            if t != 0.0 {
                for c in 0..6 {
                    res[i * 6 + c] += b[k * 6 + c] * t;
                }
            }
        }
    }
    res
}

/// Subtract `∂ qfrc_bias / ∂ qvel` from `qderiv` (`mjd_rne_vel`), laid out
/// densely: per body, one 6-vector per dof column.
pub fn rne_vel(m: &Model, d: &Data, qderiv: &mut [f64]) {
    let (nv, nb) = (m.nv, m.bodies.len());
    let mut dcvel = vec![0.0; nb * nv * 6];
    let mut dcdofdot = vec![0.0; nv * nv * 6];
    let mut dcacc = vec![0.0; nb * nv * 6];
    let mut dcfrc = vec![0.0; nb * nv * 6];
    let w = nv * 6;
    let copy_parent = |buf: &mut Vec<f64>, i: usize| {
        let p = m.bodies[i].parent;
        if i == 0 || m.bodies[p].weldid == 0 {
            return;
        }
        let (a, b) = buf.split_at_mut(i * w);
        b[..w].copy_from_slice(&a[p * w..p * w + w]);
    };
    // Dcvel, Dcdofdot (`mjd_comVel_vel`).
    for i in 1..nb {
        copy_parent(&mut dcvel, i);
        let b = &m.bodies[i];
        let mut j = b.dofadr;
        while j < b.dofadr + b.dofnum {
            let jt = m.joints[m.dofs[j].jnt].ty;
            let add_cdof = |dcvel: &mut Vec<f64>, k: usize| {
                for c in 0..6 {
                    dcvel[i * w + k * 6 + c] += d.cdof[k][c];
                }
            };
            let dofdot = |dcvel: &Vec<f64>, dcdofdot: &mut Vec<f64>, k: usize| {
                let mt = transpose6(&cross_motion_vel(&d.cdof[k]));
                let r = mul_rows6(&dcvel[i * w..i * w + w], nv, &mt);
                dcdofdot[k * w..k * w + w].copy_from_slice(&r);
            };
            match jt {
                JointType::Free | JointType::Ball => {
                    if jt == JointType::Free {
                        for k in 0..3 {
                            add_cdof(&mut dcvel, j + k);
                        }
                        j += 3;
                    }
                    for k in 0..3 {
                        dofdot(&dcvel, &mut dcdofdot, j + k);
                    }
                    for k in 0..3 {
                        add_cdof(&mut dcvel, j + k);
                    }
                    j += 3;
                }
                _ => {
                    dofdot(&dcvel, &mut dcdofdot, j);
                    add_cdof(&mut dcvel, j);
                    j += 1;
                }
            }
        }
    }
    // Dcacc and Dcfrcbody, forward.
    for i in 1..nb {
        copy_parent(&mut dcacc, i);
        let b = &m.bodies[i];
        for j in b.dofadr..b.dofadr + b.dofnum {
            for c in 0..6 {
                dcacc[i * w + j * 6 + c] += d.cdof_dot[j][c];
            }
            let q = d.qvel[j];
            for k in 0..w {
                dcacc[i * w + k] += dcdofdot[j * w + k] * q;
            }
        }
        let dmul = mul_inert_vec_vel(&d.cinert[i]);
        let f = mul_rows6(&dcacc[i * w..i * w + w], nv, &transpose6(&dmul));
        dcfrc[i * w..i * w + w].copy_from_slice(&f);
        let tmp = mul_inert_vec(&d.cinert[i], &d.cvel[i]);
        let mut mat = cross_force_vel(&tmp);
        let mat1 = cross_force_frc(&d.cvel[i]);
        // mat2 = mat1 · dmul (`mju_mulMatMat`).
        let mut mat2 = [0.0; 36];
        for r in 0..6 {
            for k in 0..6 {
                let t = mat1[r * 6 + k];
                if t != 0.0 {
                    for c in 0..6 {
                        mat2[r * 6 + c] += dmul[k * 6 + c] * t;
                    }
                }
            }
        }
        for k in 0..36 {
            mat[k] += mat2[k];
        }
        let t = mul_rows6(&dcvel[i * w..i * w + w], nv, &transpose6(&mat));
        for k in 0..w {
            dcfrc[i * w + k] += t[k];
        }
    }
    // Backward: children into parents.
    for i in (1..nb).rev() {
        let p = m.bodies[i].parent;
        if m.bodies[p].weldid == 0 {
            continue;
        }
        for k in 0..w {
            dcfrc[p * w + k] += dcfrc[i * w + k];
        }
    }
    // qDeriv −= D(cdof · cfrc_body), on each dof's row.
    for j in 0..nv {
        let i = m.dofs[j].body;
        for &c in &m.dof_d_rows[j] {
            let row = mj_dot(&dcfrc[i * w + c * 6..i * w + c * 6 + 6], &d.cdof[j], 6);
            qderiv[j * nv + c] -= row;
        }
    }
}

/// `qderiv += Jᵀ·b·J` for one sparse row `J` (`addJTBJSparse`, n = 1):
/// each of its nonzeros `k` adds `J·(J_k·b)` to row `k`, on that row's
/// sparsity.
pub fn add_jtbj_row(m: &Model, j: &[f64], b: f64, qderiv: &mut [f64]) {
    let nv = m.nv;
    for k in 0..nv {
        if j[k] == 0.0 {
            continue;
        }
        let scl = j[k] * b;
        for &p in &m.dof_d_rows[k] {
            if j[p] != 0.0 {
                qderiv[k * nv + p] += j[p] * scl;
            }
        }
    }
}

/// Whether the sorted dofs `colind` all lie on one chain of ancestors
/// (`isSingleChain`): walking up from the last, each earlier one is met.
pub fn is_single_chain(m: &Model, colind: &[usize]) -> bool {
    let Some(&last) = colind.last() else {
        return true;
    };
    let mut dof = last as isize;
    for &ck in colind[..colind.len() - 1].iter().rev() {
        let ck = ck as isize;
        while dof > ck {
            dof = m.dofs[dof as usize].parent.map_or(-1, |p| p as isize);
        }
        if dof < ck {
            return false;
        }
    }
    true
}

/// A tendon's Jacobian sparsity (`makeTendonSparse`, `ten_J_colind`),
/// sorted: a fixed tendon's joints' dofs; a spatial tendon's, the dofs of
/// its wrap objects' bodies up to (not including) their lowest common
/// ancestor.
pub fn tendon_j_colind(m: &Model, t: usize) -> Vec<usize> {
    let ten = &m.tendons[t];
    let mut colind: Vec<usize> = Vec::new();
    if !ten.spatial {
        for w in &ten.wraps {
            if let Wrap::Joint { dof, .. } = w {
                colind.push(*dof);
            }
        }
    } else {
        let wrap_body = |w: &Wrap| match w {
            Wrap::Site(s) => Some(m.sites[*s].body),
            Wrap::Geom { geom, .. } => Some(m.geoms[*geom].body),
            _ => None,
        };
        let mut lca: Option<usize> = None;
        for b in ten.wraps.iter().filter_map(wrap_body) {
            lca = Some(match lca {
                None => b,
                Some(mut a) => {
                    let mut b = b;
                    while a != b {
                        if a > b {
                            a = m.bodies[a].parent;
                        } else {
                            b = m.bodies[b].parent;
                        }
                    }
                    a
                }
            });
        }
        let lca = lca.unwrap_or(0);
        for b in ten.wraps.iter().filter_map(wrap_body) {
            let mut bid = b;
            while bid > lca {
                let body = &m.bodies[bid];
                for dof in body.dofadr..body.dofadr + body.dofnum {
                    if !colind.contains(&dof) {
                        colind.push(dof);
                    }
                }
                bid = body.parent;
            }
        }
    }
    colind.sort_unstable();
    colind
}

/// Whether two bodies, by the bodies they are welded to, are on one
/// kinematic chain (`isSameBodyChain`): one's last dof an ancestor of the
/// other's, or either with none.
fn is_same_body_chain(m: &Model, b0: usize, b1: usize) -> bool {
    let last = |b: usize| {
        let w = &m.bodies[m.bodies[b].weldid];
        (w.dofnum > 0).then(|| (w.dofadr + w.dofnum - 1) as isize)
    };
    let (Some(mut d0), Some(mut d1)) = (last(b0), last(b1)) else {
        return true;
    };
    if d0 < d1 {
        std::mem::swap(&mut d0, &mut d1);
    }
    while d0 > d1 {
        d0 = m.dofs[d0 as usize].parent.map_or(-1, |p| p as isize);
    }
    d0 == d1
}

/// Whether an actuator acts along one chain of ancestors alone
/// (`actuatorIsSingleChain`), so that its velocity derivative fits
/// `qDeriv`'s sparsity. One that spans branches is left out of `qDeriv`
/// and integrated explicitly.
pub fn actuator_is_single_chain(m: &Model, d: &Data, ai: usize) -> bool {
    let a = &m.actuators[ai];
    match a.trn {
        Trn::Joint(_) | Trn::JointInParent(_) | Trn::So3Joint(_) => true,
        Trn::Tendon(t) => is_single_chain(m, &tendon_j_colind(m, t)),
        Trn::SliderCrank { crank, slider, .. } => {
            is_same_body_chain(m, m.sites[crank].body, m.sites[slider].body)
        }
        Trn::Site { site, refsite } => refsite
            .is_none_or(|r| is_same_body_chain(m, m.sites[site].body, m.sites[r].body)),
        Trn::So3Site { site, refsite } => {
            is_same_body_chain(m, m.sites[site].body, m.sites[refsite].body)
        }
        // The moment's nonzeros: the dofs of the body's contacts.
        Trn::Body(_) => {
            let nv = m.nv;
            let row = &d.actuator_moment[a.outadr * nv..(a.outadr + 1) * nv];
            let colind: Vec<usize> = (0..nv).filter(|&k| row[k] != 0.0).collect();
            is_single_chain(m, &colind)
        }
    }
}

/// MuJoCo's free-body test (`mj_isFreeBody`): one free joint, alone in
/// its tree.
pub fn is_free_body(m: &Model, b: usize) -> bool {
    let body = &m.bodies[b];
    if body.jntnum != 1 || m.joints[body.jntadr].ty != JointType::Free {
        return false;
    }
    let adr = m.joints[body.jntadr].dofadr;
    m.tree_dofnum[m.dof_treeid[adr]] == 6 && body.subtreemass == body.mass
}

/// `M − h·∂f/∂v` for a free body's 6 dofs with its bias derivative
/// (`mjd_freeMhat`), from `qderiv` without the bias term.
pub fn free_mhat(m: &Model, d: &Data, b: usize, h: f64, qderiv: &[f64]) -> [f64; 36] {
    let nv = m.nv;
    let adr = m.joints[m.bodies[b].jntadr].dofadr;
    let mut a = [0.0; 36];
    for r in 0..6 {
        let row = adr + r;
        for c in m.dof_ancestors[row].iter().copied().chain([row]) {
            let cc = c - adr;
            a[6 * r + cc] = d.m[row * nv + c];
            a[6 * cc + r] = d.m[row * nv + c];
        }
    }
    for r in 0..6 {
        let row = adr + r;
        for &c in &m.dof_d_rows[row] {
            a[6 * r + (c - adr)] -= h * qderiv[row * nv + c];
        }
    }
    let body = &m.bodies[b];
    let s = sub(d.xipos[b], d.xpos[b]);
    let (lin, rot) = free_bias_blocks(
        body.mass,
        &d.xmat[b],
        &d.ximat[b],
        body.inertia,
        s,
        [d.qvel[adr + 3], d.qvel[adr + 4], d.qvel[adr + 5]],
    );
    let h_mass = -h * body.mass;
    for r in 0..3 {
        for c in 0..3 {
            a[6 * r + 3 + c] += h_mass * lin[3 * r + c];
            a[6 * (3 + r) + 3 + c] += h * rot[3 * r + c];
        }
    }
    a
}

/// `freeBias_vel_blocks`.
fn free_bias_blocks(mass: f64, r: &M3, xi: &M3, inertia: V3, s: V3, qrot: V3) -> (M3, M3) {
    let w = mat_vec(r, qrot);
    let mut xii = [0.0; 9];
    for i in 0..3 {
        xii[3 * i] = xi[3 * i] * inertia[0];
        xii[3 * i + 1] = xi[3 * i + 1] * inertia[1];
        xii[3 * i + 2] = xi[3 * i + 2] * inertia[2];
    }
    let mut iw = [0.0; 9];
    iw[0] = xii[0] * xi[0] + xii[1] * xi[1] + xii[2] * xi[2];
    iw[4] = xii[3] * xi[3] + xii[4] * xi[4] + xii[5] * xi[5];
    iw[8] = xii[6] * xi[6] + xii[7] * xi[7] + xii[8] * xi[8];
    iw[1] = xii[0] * xi[3] + xii[1] * xi[4] + xii[2] * xi[5];
    iw[3] = iw[1];
    iw[2] = xii[0] * xi[6] + xii[1] * xi[7] + xii[2] * xi[8];
    iw[6] = iw[2];
    iw[5] = xii[3] * xi[6] + xii[4] * xi[7] + xii[5] * xi[8];
    iw[7] = iw[5];
    let ws = cross(w, s);
    let iww = mat_vec(&iw, w);
    let wds = w[0] * s[0] + w[1] * s[1] + w[2] * s[2];
    let k = [
        s[0] * w[0] - wds,
        s[0] * w[1] - ws[2],
        s[0] * w[2] + ws[1],
        s[1] * w[0] + ws[2],
        s[1] * w[1] - wds,
        s[1] * w[2] - ws[0],
        s[2] * w[0] - ws[1],
        s[2] * w[1] + ws[0],
        s[2] * w[2] - wds,
    ];
    let lin = mat_mul(&k, r);
    let mut cm = [0.0; 9];
    for c in 0..3 {
        let sk0 = s[1] * k[6 + c] - s[2] * k[3 + c];
        let sk1 = s[2] * k[c] - s[0] * k[6 + c];
        let sk2 = s[0] * k[3 + c] - s[1] * k[c];
        let wi0 = w[1] * iw[6 + c] - w[2] * iw[3 + c];
        let wi1 = w[2] * iw[c] - w[0] * iw[6 + c];
        let wi2 = w[0] * iw[3 + c] - w[1] * iw[c];
        cm[c] = -mass * sk0
            + wi0
            + if c == 1 {
                iww[2]
            } else if c == 2 {
                -iww[1]
            } else {
                0.0
            };
        cm[3 + c] = -mass * sk1
            + wi1
            + if c == 0 {
                -iww[2]
            } else if c == 2 {
                iww[0]
            } else {
                0.0
            };
        cm[6 + c] = -mass * sk2
            + wi2
            + if c == 0 {
                iww[1]
            } else if c == 1 {
                -iww[0]
            } else {
                0.0
            };
    }
    let tmp = mat_t_mul(r, &cm);
    (lin, mat_mul(&tmp, r))
}

/// `mju_factorLU6` then `mju_solveLU6`: `A x = b`, `None` when singular.
pub fn solve_lu6(mut a: [f64; 36], b: &[f64]) -> Option<[f64; 6]> {
    let mut pivot = [0usize; 6];
    for k in 0..6 {
        pivot[k] = k;
        let mut maxval = a[k * 6 + k].abs();
        let mut maxrow = k;
        for i in k + 1..6 {
            let v = a[i * 6 + k].abs();
            if v > maxval {
                maxval = v;
                maxrow = i;
            }
        }
        if maxval < MINVAL {
            return None;
        }
        if maxrow != k {
            pivot[k] = maxrow;
            for j in 0..6 {
                a.swap(k * 6 + j, maxrow * 6 + j);
            }
        }
        let diaginv = 1.0 / a[k * 6 + k];
        for i in k + 1..6 {
            a[i * 6 + k] *= diaginv;
            let aik = a[i * 6 + k];
            for j in k + 1..6 {
                a[i * 6 + j] -= aik * a[k * 6 + j];
            }
        }
    }
    let mut x = [b[0], b[1], b[2], b[3], b[4], b[5]];
    for i in 0..6 {
        if pivot[i] != i {
            x.swap(i, pivot[i]);
        }
        for j in 0..i {
            x[i] -= a[i * 6 + j] * x[j];
        }
    }
    for i in (0..6).rev() {
        for j in i + 1..6 {
            x[i] -= a[i * 6 + j] * x[j];
        }
        x[i] /= a[i * 6 + i];
    }
    Some(x)
}

/// MuJoCo's sparse LU without fill-in (`mju_factorLUSparse`) on rows
/// `rows` (each sorted, holding its diagonal), dense storage.
pub fn factor_lu_sparse(lu: &mut [f64], rows: &[Vec<usize>]) {
    let n = rows.len();
    let mut remaining: Vec<usize> = rows.iter().map(|r| r.len()).collect();
    for i in (0..n).rev() {
        remaining[i] -= 1;
        let lii = lu[i * n + i];
        for j in (0..i).rev() {
            if remaining[j] == 0 || rows[j][remaining[j] - 1] != i {
                continue;
            }
            remaining[j] -= 1;
            lu[j * n + i] /= lii;
            let luji = lu[j * n + i];
            for &k in &rows[j][..remaining[j]] {
                lu[j * n + k] -= lu[i * n + k] * luji;
            }
        }
    }
}

/// `mju_solveLUSparse`.
pub fn solve_lu_sparse(lu: &[f64], rows: &[Vec<usize>], vec: &[f64]) -> Vec<f64> {
    let n = rows.len();
    let mut res = vec![0.0; n];
    let diag = |i: usize| rows[i].iter().position(|&c| c == i).unwrap();
    let mut packed = Vec::new();
    for i in (0..n).rev() {
        res[i] = vec[i];
        let d1 = diag(i) + 1;
        if rows[i].len() > d1 {
            let cols = &rows[i][d1..];
            packed.clear();
            packed.extend(cols.iter().map(|&c| lu[i * n + c]));
            res[i] -= mj_dot_sparse(&packed, &res, cols);
        }
    }
    for i in 0..n {
        let dd = diag(i);
        if dd > 0 {
            let cols = &rows[i][..dd];
            packed.clear();
            packed.extend(cols.iter().map(|&c| lu[i * n + c]));
            res[i] -= mj_dot_sparse(&packed, &res, cols);
        }
        res[i] /= lu[i * n + i];
    }
    res
}
