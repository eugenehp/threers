//! MuJoCo's constraint solvers (`engine_solver.c`): the primal problem
//! `min ½‖qacc − qacc_smooth‖²_M + s(J·qacc − aref)` by Newton's method or
//! conjugate gradients, with MuJoCo's exact line search; and the dual
//! problem by projected Gauss-Seidel.

use super::constraint::{self, EfcState, EfcType};
use super::math::*;
use super::model::*;
use super::{island, smooth, Data};
use threers::loaders::robot::SolverKind;

/// Solve for `qacc` and the constraint forces (`mj_fwdConstraint`): over
/// each constraint island on its own, as MuJoCo does unless islands are
/// off, else over everything at once.
pub fn fwd_constraint(m: &Model, d: &mut Data) {
    let nv = m.nv;
    d.qfrc_constraint = vec![0.0; nv];
    let nefc = d.efc_pos.len();
    if nefc == 0 {
        d.qacc = d.qacc_smooth.clone();
        d.solver_niter = 0;
        d.islands = None;
        return;
    }
    let jas = constraint::mul_jac(d, nv, &d.qacc_smooth);
    d.efc_b = (0..nefc).map(|i| jas[i] - d.efc_aref[i]).collect();
    let islands = island::find(m, d);
    d.islands = islands.clone();
    warmstart(m, d, islands.as_ref());
    // The implicit flex metric solves the whole system at once (MuJoCo
    // turns islands off for it), after the island-aware warm start.
    match islands.filter(|_| !super::efm::flex_cg(m)) {
        Some(isl) => {
            for (dofs, rows) in isl.dofs.iter().zip(&isl.efcs) {
                let mut s = island::restrict(d, nv, dofs, rows);
                match m.opt.solver {
                    SolverKind::Newton => primal(m, &mut s, true, true),
                    SolverKind::CG => primal(m, &mut s, false, true),
                    SolverKind::PGS => pgs(m, &mut s),
                }
                if m.opt.noslip_iterations > 0 {
                    noslip(m, &mut s);
                }
                for (a, &k) in dofs.iter().enumerate() {
                    d.qacc[k] = s.qacc[a];
                    d.qfrc_constraint[k] = s.qfrc_constraint[a];
                }
                for (a, &i) in rows.iter().enumerate() {
                    d.efc_force[i] = s.efc_force[a];
                    d.efc_state[i] = s.efc_state[a];
                }
                for &i in rows {
                    let id = d.efc_id[i];
                    if matches!(
                        d.efc_type[i],
                        EfcType::ContactElliptic
                            | EfcType::ContactPyramidal
                            | EfcType::ContactFrictionless
                    ) {
                        d.contacts[id] = s.contacts[id].clone();
                    }
                }
                d.solver_niter = d.solver_niter.max(s.solver_niter);
            }
        }
        None => {
            match m.opt.solver {
                SolverKind::Newton => primal(m, d, true, false),
                SolverKind::CG => primal(m, d, false, false),
                SolverKind::PGS => pgs(m, d),
            }
            if m.opt.noslip_iterations > 0 {
                noslip(m, d);
            }
        }
    }
    if m.opt.solver == SolverKind::PGS || m.opt.noslip_iterations > 0 {
        dual_finish(m, d);
    }
    // (Sleeping dofs keep whatever acceleration they were given; the
    // integrator passes them by.)
}

/// The dual solvers' forces in joint space (`dualFinish`).
fn dual_finish(m: &Model, d: &mut Data) {
    let nv = m.nv;
    d.qfrc_constraint = constraint::mul_jac_t(d, nv, &d.efc_force);
    let mut x = d.qfrc_constraint.clone();
    solve_m(d, &mut x);
    for k in 0..nv {
        x[k] += d.qacc_smooth[k];
    }
    d.qacc = x;
}

/// `M · v` over the problem's own dofs.
fn mul_m(d: &Data, v: &[f64]) -> Vec<f64> {
    smooth::mul_sym(&d.m, &d.m_rows, v)
}

/// `M⁻¹ · x` over the problem's own dofs.
fn solve_m(d: &Data, x: &mut [f64]) {
    solve_ld(&d.qld, &d.qld_diaginv, &d.m_rows, x);
}

fn warmstart(m: &Model, d: &mut Data, islands: Option<&island::Islands>) {
    let nv = m.nv;
    if !m.opt.warmstart {
        d.qacc = d.qacc_smooth.clone();
        d.efc_force.iter_mut().for_each(|x| *x = 0.0);
        return;
    }
    d.qacc = d.qacc_warmstart.clone();
    let jaw = constraint::mul_jac(d, nv, &d.qacc_warmstart);
    let jar: Vec<f64> = (0..jaw.len()).map(|i| jaw[i] - d.efc_aref[i]).collect();
    let mut cost_warm = constraint::update(d, &jar, false);
    if m.opt.solver == SolverKind::PGS {
        // The dual cost of the warm forces; zero if better.
        let f = d.efc_force.clone();
        let ar = ar_matrix(m, d);
        let n = f.len();
        let mut c = (0..n).map(|i| f[i] * d.efc_b[i]).sum::<f64>();
        for i in 0..n {
            c += 0.5 * f[i] * (0..n).map(|j| ar[i * n + j] * f[j]).sum::<f64>();
        }
        if c > 0.0 {
            d.efc_force.iter_mut().for_each(|x| *x = 0.0);
        }
        unconstrained_smooth(d, islands);
        return;
    }
    let ma = mul_m(d, &d.qacc_warmstart);
    for i in 0..nv {
        cost_warm += 0.5 * (ma[i] - d.qfrc_smooth[i]) * (d.qacc_warmstart[i] - d.qacc_smooth[i]);
    }
    let b = d.efc_b.clone();
    let cost_smooth = constraint::update(d, &b, false);
    if cost_warm > cost_smooth {
        d.qacc = d.qacc_smooth.clone();
    }
    unconstrained_smooth(d, islands);
}

/// With islands, dofs in none keep their smooth acceleration.
fn unconstrained_smooth(d: &mut Data, islands: Option<&island::Islands>) {
    if let Some(isl) = islands {
        let mut constrained = vec![false; d.qacc.len()];
        for dofs in &isl.dofs {
            for &k in dofs {
                constrained[k] = true;
            }
        }
        for (k, c) in constrained.iter().enumerate() {
            if !c {
                d.qacc[k] = d.qacc_smooth[k];
            }
        }
    }
}

/// What the line search works with.
struct Ctx {
    nv: usize,
    nefc: usize,
    ne: usize,
    nf: usize,
    qacc: Vec<f64>,
    ma: Vec<f64>,
    jaref: Vec<f64>,
    grad: Vec<f64>,
    mgrad: Vec<f64>,
    search: Vec<f64>,
    mv: Vec<f64>,
    jv: Vec<f64>,
    quad: Vec<[f64; 9]>,
    quad_gauss: [f64; 3],
    scale: f64,
    /// Newton: the Hessian `M + Jᵀ·D·J`'s Cholesky factor over the
    /// quadratic rows, and with the cones' Hessians added by rank-one
    /// updates when any row is in a cone.
    l: Vec<f64>,
    lcone: Vec<f64>,
    ncone: usize,
    /// The implicit flex metric is on (`flg_flex`): `M̃·v`, `M̃⁻¹`, and the
    /// smooth force shifted by `c`.
    flex: bool,
    qfrc_smooth: Vec<f64>,
    /// Sparse (from 60 dofs): the Hessian's pattern by rows and MuJoCo's
    /// reverse Cholesky factor of it; `lcone` then holds that factor's
    /// values with the cones added.
    hrows: Vec<Vec<usize>>,
    sp: Option<super::sparse::Factor>,
}

fn update_constraint(m: &Model, d: &mut Data, c: &mut Ctx, cone_hessian: bool) {
    let nv = c.nv;
    constraint::update(d, &c.jaref, cone_hessian);
    d.qfrc_constraint = if d.efc_cols.is_empty() {
        constraint::mul_jac_t(d, nv, &d.efc_force)
    } else {
        // Sparse: each dof's column of `J` dotted with the forces (`JT`).
        let mut col_rows: Vec<Vec<usize>> = vec![Vec::new(); nv];
        for (k, cols) in d.efc_cols.iter().enumerate() {
            for &cc in cols {
                col_rows[cc].push(k);
            }
        }
        (0..nv)
            .map(|cc| {
                let rows = &col_rows[cc];
                let vals: Vec<f64> = rows.iter().map(|&k| d.efc_j[k * nv + cc]).collect();
                mj_dot_sparse(&vals, &d.efc_force, rows)
            })
            .collect()
    };
    c.ncone = d.efc_state.iter().filter(|s| **s == EfcState::Cone).count();
    let mut gauss = 0.0;
    for i in 0..nv {
        gauss += 0.5 * (c.ma[i] - c.qfrc_smooth[i]) * (c.qacc[i] - d.qacc_smooth[i]);
    }
    c.quad_gauss[0] = gauss;
    let _ = m;
}

fn update_grad(d: &Data, c: &mut Ctx) {
    for i in 0..c.nv {
        c.grad[i] = c.ma[i] - c.qfrc_smooth[i] - d.qfrc_constraint[i];
    }
}

fn update_mgrad(m: &Model, d: &Data, c: &mut Ctx, newton: bool) {
    if newton {
        if let Some(f) = &c.sp {
            let l = if c.ncone > 0 { &c.lcone } else { &f.l };
            c.mgrad = f.solve(l, &c.grad);
            return;
        }
        let l = if c.ncone > 0 { &c.lcone } else { &c.l };
        c.mgrad = chol_solve(l, &c.grad, c.nv);
    } else {
        c.mgrad = c.grad.clone();
        if c.flex {
            c.mgrad = super::efm::prec(m, d, &c.grad);
        } else {
            solve_m(d, &mut c.mgrad);
        }
    }
}

/// `H = M + Jᵀ·D·J` over the quadratic rows, lower triangle
/// (`MakeHessian`, dense): `Jᵀ·D·J` first, row by row, then `M`.
fn make_hessian(d: &Data, c: &mut Ctx) {
    let (nv, n) = (c.nv, c.nefc);
    let mut l = vec![0.0; nv * nv];
    for j in 0..n {
        let w = if d.efc_state[j] == EfcState::Quadratic {
            d.efc_d[j]
        } else {
            0.0
        };
        if w == 0.0 {
            continue;
        }
        let row = &d.efc_j[j * nv..(j + 1) * nv];
        for i in 0..nv {
            let tmp = row[i];
            if tmp == 0.0 {
                continue;
            }
            let scl = tmp * w;
            for k in 0..=i {
                l[i * nv + k] += row[k] * scl;
            }
        }
    }
    for i in 0..nv {
        for &k in &d.m_rows[i] {
            l[i * nv + k] += d.m[i * nv + k];
        }
        l[i * nv + i] += d.m[i * nv + i];
    }
    c.l = l;
    // Sparse: the pattern and its elimination order, once per solve.
    if !d.efc_cols.is_empty() && c.sp.is_none() {
        c.hrows = super::sparse::hessian_pattern(nv, &d.efc_cols, &d.m_rows);
        c.sp = Some(super::sparse::Factor::symbolic(&super::sparse::upper_of(
            &c.hrows,
        )));
    }
}

/// Factor the Hessian (`FactorizeHessian`), rebuilding it first when
/// asked, then fold in the cones.
fn factorize_hessian(d: &Data, c: &mut Ctx, recompute: bool) {
    if recompute {
        make_hessian(d, c);
    }
    if let Some(f) = &mut c.sp {
        let nv = c.nv;
        let h: Vec<Vec<(usize, f64)>> = c
            .hrows
            .iter()
            .enumerate()
            .map(|(r, cols)| cols.iter().map(|&k| (k, c.l[r * nv + k])).collect())
            .collect();
        f.numeric(&h, MINVAL);
    } else {
        chol_factor(&mut c.l, c.nv, MINVAL);
    }
    if c.ncone > 0 {
        hessian_cone(d, c);
    }
}

/// The cones' Hessians added to the factor by rank-one updates
/// (`HessianCone`, dense).
fn hessian_cone(d: &Data, c: &mut Ctx) {
    let (nv, n) = (c.nv, c.nefc);
    if let Some(f) = &c.sp {
        // Sparse: `L'·J` over the contact's columns.
        let mut lcone = f.l.clone();
        let mut i = 0;
        while i < n {
            if d.efc_state[i] != EfcState::Cone {
                i += 1;
                continue;
            }
            let con = &d.contacts[d.efc_id[i]];
            let dim = con.dim;
            let mut local = con.h[..dim * dim].to_vec();
            chol_factor(&mut local, dim, MINVAL);
            let cols = &d.efc_cols[i];
            let nnz = cols.len();
            let mut ltj = vec![0.0; dim * nnz];
            for r in 0..dim {
                for cc in 0..=r {
                    let scl = local[r * dim + cc];
                    for (k, &col) in cols.iter().enumerate() {
                        ltj[cc * nnz + k] += d.efc_j[(i + r) * nv + col] * scl;
                    }
                }
            }
            for r in 0..dim {
                f.update(&mut lcone, &ltj[r * nnz..(r + 1) * nnz], cols, true);
            }
            i += dim;
        }
        c.lcone = lcone;
        return;
    }
    c.lcone = c.l.clone();
    let mut i = 0;
    while i < n {
        if d.efc_state[i] != EfcState::Cone {
            i += 1;
            continue;
        }
        let con = &d.contacts[d.efc_id[i]];
        let dim = con.dim;
        let mut local = con.h[..dim * dim].to_vec();
        chol_factor(&mut local, dim, MINVAL);
        let mut ltj = vec![0.0; dim * nv];
        for r in 0..dim {
            for cc in 0..=r {
                let scl = local[r * dim + cc];
                for k in 0..nv {
                    ltj[cc * nv + k] += d.efc_j[(i + r) * nv + k] * scl;
                }
            }
        }
        for r in 0..dim {
            chol_update(&mut c.lcone, &mut ltj[r * nv..(r + 1) * nv], nv, true);
        }
        i += dim;
    }
}

/// Update the factor for rows that entered or left the quadratic state
/// (`HessianIncremental`); refactor from scratch if accuracy is lost.
fn hessian_incremental(d: &Data, c: &mut Ctx, oldstate: &[EfcState]) {
    let (nv, n) = (c.nv, c.nefc);
    for i in 0..n {
        let was = oldstate[i] == EfcState::Quadratic;
        let is = d.efc_state[i] == EfcState::Quadratic;
        if was == is {
            continue;
        }
        let sq = d.efc_d[i].sqrt();
        if let Some(f) = &mut c.sp {
            let cols = &d.efc_cols[i];
            let x: Vec<f64> = cols.iter().map(|&k| d.efc_j[i * nv + k] * sq).collect();
            let mut l = std::mem::take(&mut f.l);
            let rank = f.update(&mut l, &x, cols, is);
            f.l = l;
            if rank < nv {
                factorize_hessian(d, c, true);
                return;
            }
            continue;
        }
        let mut x: Vec<f64> = d.efc_j[i * nv..(i + 1) * nv]
            .iter()
            .map(|v| v * sq)
            .collect();
        if chol_update(&mut c.l, &mut x, nv, is) < nv {
            factorize_hessian(d, c, true);
            return;
        }
    }
    if c.ncone > 0 {
        hessian_cone(d, c);
    }
}

fn prepare(d: &Data, c: &mut Ctx) {
    let nv = c.nv;
    c.quad_gauss[1] = mj_dot(&c.search, &c.ma, nv) - mj_dot(&c.qfrc_smooth, &c.search, nv);
    c.quad_gauss[2] = 0.5 * mj_dot(&c.search, &c.mv, nv);
    let mut i = 0;
    while i < c.nefc {
        let dd = d.efc_d[i];
        let dj0 = dd * c.jaref[i];
        let mut q = [0.0; 9];
        q[0] = c.jaref[i] * dj0;
        q[1] = c.jv[i] * dj0;
        q[2] = c.jv[i] * dd * c.jv[i];
        if d.efc_type[i] == EfcType::ContactElliptic {
            let con = &d.contacts[d.efc_id[i]];
            let (dim, mu, fr) = (con.dim, con.mu, con.friction);
            for j in 1..dim {
                let djj = d.efc_d[i + j] * c.jaref[i + j];
                q[0] += c.jaref[i + j] * djj;
                q[1] += c.jv[i + j] * djj;
                q[2] += c.jv[i + j] * d.efc_d[i + j] * c.jv[i + j];
            }
            let (mut uu, mut uv, mut vv) = (0.0, 0.0, 0.0);
            for j in 1..dim {
                let u = c.jaref[i + j] * fr[j - 1];
                let v = c.jv[i + j] * fr[j - 1];
                uu += u * u;
                uv += u * v;
                vv += v * v;
            }
            q[3] = c.jaref[i] * mu;
            q[4] = c.jv[i] * mu;
            q[5] = uu;
            q[6] = uv;
            q[7] = vv;
            q[8] = dd / (mu * mu * (1.0 + mu * mu));
            q[0] *= 0.5;
            q[2] *= 0.5;
            c.quad[i] = q;
            i += dim;
        } else {
            q[0] *= 0.5;
            q[2] *= 0.5;
            c.quad[i] = q;
            i += 1;
        }
    }
}

fn friction_cost(x: f64, f: f64, rf: f64, dd: f64) -> f64 {
    if -rf < x && x < rf {
        0.5 * dd * x * x
    } else if x <= -rf {
        f * (-0.5 * rf - x)
    } else {
        f * (-0.5 * rf + x)
    }
}

fn friction_cost_dif(start: f64, x: f64, f: f64, rf: f64, dd: f64) -> f64 {
    let zone = |v: f64| {
        if -rf < v && v < rf {
            0
        } else if v <= -rf {
            -1
        } else {
            1
        }
    };
    match (zone(start), zone(x)) {
        (0, 0) => 0.5 * dd * (x - start) * (x + start),
        (-1, -1) => f * (start - x),
        (1, 1) => f * (x - start),
        _ => friction_cost(x, f, rf, dd) - friction_cost(start, f, rf, dd),
    }
}

fn elliptic_cost_dif(q: &[f64; 9], alpha: f64, mu: f64, dm: f64) -> f64 {
    let (u0, v0, uu, uv, vv) = (q[3], q[4], q[5], q[6], q[7]);
    let (zone0, t0) = if uu <= 0.0 {
        (if u0 < 0.0 { 2 } else { 1 }, 0.0)
    } else {
        let t0 = uu.sqrt();
        (
            if u0 >= mu * t0 {
                1
            } else if mu * u0 + t0 <= 0.0 {
                2
            } else {
                3
            },
            t0,
        )
    };
    let n = u0 + alpha * v0;
    let tsqr = uu + alpha * (2.0 * uv + alpha * vv);
    let (za, t) = if tsqr <= 0.0 {
        (if n < 0.0 { 2 } else { 1 }, 0.0)
    } else {
        let t = tsqr.sqrt();
        (
            if n >= mu * t {
                1
            } else if mu * n + t <= 0.0 {
                2
            } else {
                3
            },
            t,
        )
    };
    match (zone0, za) {
        (1, 1) => 0.0,
        (2, 2) => alpha * alpha * q[2] + alpha * q[1],
        (3, 3) => {
            let tsd = alpha * (2.0 * uv + alpha * vv);
            let td = tsd / (t + t0);
            let rd = alpha * v0 - mu * td;
            let r0 = u0 - mu * t0;
            0.5 * dm * rd * (2.0 * r0 + rd)
        }
        (3, 2) => {
            let b0 = mu * u0 + t0;
            alpha * (alpha * q[2] + q[1]) + 0.5 * dm * b0 * b0
        }
        (2, 3) => {
            let b = mu * n + t;
            alpha * (alpha * q[2] + q[1]) - 0.5 * dm * b * b
        }
        (1, 2) => alpha * alpha * q[2] + alpha * q[1] + q[0],
        (1, 3) => {
            let r = n - mu * t;
            0.5 * dm * r * r
        }
        (3, 1) => {
            let r0 = u0 - mu * t0;
            -0.5 * dm * r0 * r0
        }
        (2, 1) => -q[0],
        _ => 0.0,
    }
}

#[derive(Clone, Copy, Default)]
struct Pnt {
    alpha: f64,
    cost: f64,
    d0: f64,
    d1: f64,
}

fn eval(d: &Data, c: &Ctx, alpha: f64, ls_iter: &mut usize) -> Pnt {
    *ls_iter += 1;
    let mut cost = 0.0;
    let mut der = [0.0; 2];
    let mut qt = [0.0, c.quad_gauss[1], c.quad_gauss[2]];
    let mut i = 0;
    while i < c.nefc {
        if i < c.ne {
            qt[1] += c.quad[i][1];
            qt[2] += c.quad[i][2];
            i += 1;
            continue;
        }
        if i < c.ne + c.nf {
            let start = c.jaref[i];
            let dir = c.jv[i];
            let x = start + alpha * dir;
            let f = d.efc_frictionloss[i];
            let dd = d.efc_d[i];
            let rf = d.efc_r[i] * f;
            cost += friction_cost_dif(start, x, f, rf, dd);
            if -rf < x && x < rf {
                der[0] += dd * x * dir;
                der[1] += dd * dir * dir;
            } else if x <= -rf {
                der[0] += -f * dir;
            } else {
                der[0] += f * dir;
            }
            i += 1;
            continue;
        }
        if d.efc_type[i] == EfcType::ContactElliptic {
            let con = &d.contacts[d.efc_id[i]];
            let (dim, mu) = (con.dim, con.mu);
            let q = &c.quad[i];
            let (u0, v0, uu, uv, vv, dm) = (q[3], q[4], q[5], q[6], q[7], q[8]);
            cost += elliptic_cost_dif(q, alpha, mu, dm);
            let n = u0 + alpha * v0;
            let tsqr = uu + alpha * (2.0 * uv + alpha * vv);
            if tsqr <= 0.0 {
                if n < 0.0 {
                    der[0] += 2.0 * alpha * q[2] + q[1];
                    der[1] += 2.0 * q[2];
                }
            } else {
                let t = tsqr.sqrt();
                if n >= mu * t {
                } else if mu * n + t <= 0.0 {
                    der[0] += 2.0 * alpha * q[2] + q[1];
                    der[1] += 2.0 * q[2];
                } else {
                    let n1 = v0;
                    let t1 = (uv + alpha * vv) / t;
                    let t2 = vv / t - (uv + alpha * vv) * t1 / (t * t);
                    der[0] += dm * (n - mu * t) * (n1 - mu * t1);
                    der[1] += dm * ((n1 - mu * t1) * (n1 - mu * t1) + (n - mu * t) * (-mu * t2));
                }
            }
            i += dim;
            continue;
        }
        let start = c.jaref[i];
        let x = start + alpha * c.jv[i];
        let cost0 = if start < 0.0 { c.quad[i][0] } else { 0.0 };
        if x < 0.0 {
            qt[0] += c.quad[i][0] - cost0;
            qt[1] += c.quad[i][1];
            qt[2] += c.quad[i][2];
        } else {
            cost -= cost0;
        }
        i += 1;
    }
    cost += alpha * alpha * qt[2] + alpha * qt[1] + qt[0];
    der[0] += 2.0 * alpha * qt[2] + qt[1];
    der[1] += 2.0 * qt[2];
    if der[1] <= 0.0 {
        der[1] = MINVAL;
    }
    Pnt {
        alpha,
        cost,
        d0: der[0],
        d1: der[1],
    }
}

fn update_bracket(
    d: &Data,
    c: &Ctx,
    p: &mut Pnt,
    cand: &[Pnt; 3],
    pnext: &mut Pnt,
    it: &mut usize,
) -> bool {
    let mut flag = false;
    for q in cand {
        if (p.d0 < 0.0 && q.d0 < 0.0 && p.d0 < q.d0) || (p.d0 > 0.0 && q.d0 > 0.0 && p.d0 > q.d0) {
            *p = *q;
            flag = true;
        }
    }
    if flag {
        *pnext = eval(d, c, p.alpha - p.d0 / p.d1, it);
    }
    flag
}

/// MuJoCo's exact line search on the piecewise-quadratic cost; the step
/// and the improvement.
fn search(m: &Model, d: &Data, c: &mut Ctx) -> (f64, f64) {
    let nv = c.nv;
    let snorm = mj_norm(&c.search);
    if snorm < MINVAL {
        return (0.0, 0.0);
    }
    let tol = m.opt.tolerance * m.opt.ls_tolerance;
    let gtol = tol * snorm / c.scale;
    c.mv = mul_m(d, &c.search);
    if c.flex {
        super::efm::mul_add(m, d, &mut c.mv, &c.search);
    }
    c.jv = constraint::mul_jac(d, nv, &c.search);
    prepare(d, c);
    let mut it = 0;
    let lsmax = m.opt.ls_iterations;
    let p0 = eval(d, c, 0.0, &mut it);
    let mut p1 = eval(d, c, p0.alpha - p0.d0 / p0.d1, &mut it);
    if p1.d0.abs() < gtol && (p1.alpha == 0.0 || p1.cost < 0.0) {
        return (p1.alpha, -p1.cost);
    }
    let dir = if p1.d0 < 0.0 { 1.0 } else { -1.0 };
    // One-sided Newton walk; `p2` trails `p1` by a step.
    let mut p2 = p0;
    while p1.d0 * dir <= -gtol && it < lsmax {
        p2 = p1;
        p1 = eval(d, c, p1.alpha - p1.d0 / p1.d1, &mut it);
        if p1.d0.abs() < gtol && p1.cost < 0.0 {
            return (p1.alpha, -p1.cost);
        }
    }
    if it >= lsmax {
        return (p1.alpha, -p1.cost);
    }
    let mut p2next = p1;
    let mut p1next = eval(d, c, p1.alpha - p1.d0 / p1.d1, &mut it);
    while it < lsmax {
        let pmid = eval(d, c, 0.5 * (p1.alpha + p2.alpha), &mut it);
        let cand = [p1next, p2next, pmid];
        let mut best: Option<usize> = None;
        for k in 0..3 {
            if cand[k].d0.abs() < gtol && best.is_none_or(|b| cand[k].cost < cand[b].cost) {
                best = Some(k);
            }
        }
        if let Some(b) = best {
            return (cand[b].alpha, -cand[b].cost);
        }
        let b1 = update_bracket(d, c, &mut p1, &cand, &mut p1next, &mut it);
        let b2 = update_bracket(d, c, &mut p2, &cand, &mut p2next, &mut it);
        if !b1 && !b2 {
            return (pmid.alpha, -pmid.cost);
        }
    }
    if p1.cost <= p2.cost && p1.cost < 0.0 {
        (p1.alpha, -p1.cost)
    } else if p2.cost <= p1.cost && p2.cost < 0.0 {
        (p2.alpha, -p2.cost)
    } else {
        (0.0, 0.0)
    }
}

/// MuJoCo's primal solver (`mj_solPrimal`): Newton or conjugate gradients.
fn primal(m: &Model, d: &mut Data, newton: bool, island: bool) {
    let nv = d.qacc.len();
    // An island scales by its own inertia.
    let scale = if island {
        1.0 / (0..nv).map(|i| d.m[i * nv + i]).sum::<f64>()
    } else {
        1.0 / (m.meaninertia * (nv.max(1) as f64))
    };
    let nefc = d.efc_pos.len();
    let elliptic = m.opt.cone == Cone::Elliptic;
    let mut c = Ctx {
        nv,
        nefc,
        ne: d.ne,
        nf: d.nf,
        qacc: d.qacc.clone(),
        ma: mul_m(d, &d.qacc),
        flex: false,
        qfrc_smooth: d.qfrc_smooth.clone(),
        jaref: Vec::new(),
        grad: vec![0.0; nv],
        mgrad: vec![0.0; nv],
        search: vec![0.0; nv],
        mv: vec![0.0; nv],
        jv: vec![0.0; nefc],
        quad: vec![[0.0; 9]; nefc],
        quad_gauss: [0.0; 3],
        scale,
        l: Vec::new(),
        lcone: Vec::new(),
        ncone: 0,
        hrows: Vec::new(),
        sp: None,
    };
    if !island && !elliptic && !newton && d.efm.is_some() {
        c.flex = true;
        let shift = &d.efm.as_ref().unwrap().c;
        c.qfrc_smooth = (0..nv).map(|i| d.qfrc_smooth[i] + shift[i]).collect();
        let qacc = c.qacc.clone();
        super::efm::mul_add(m, d, &mut c.ma, &qacc);
    }
    let ja = constraint::mul_jac(d, nv, &c.qacc);
    c.jaref = (0..nefc).map(|i| ja[i] - d.efc_aref[i]).collect();
    update_constraint(m, d, &mut c, newton && elliptic);
    update_grad(d, &mut c);
    update_mgrad(m, d, &mut c, false);
    let dotgm = |c: &Ctx| mj_dot(&c.grad, &c.mgrad, nv);
    let gnorm = |c: &Ctx| mj_norm(&c.grad);
    let flg_gap = (0.5 * c.scale * dotgm(&c)).max(0.0) < m.opt.tolerance;
    let flg_gradient = c.scale * gnorm(&c) < m.opt.tolerance;
    let mut done = flg_gap && (!newton || flg_gradient);
    if !done && newton {
        make_hessian(d, &mut c);
        factorize_hessian(d, &mut c, false);
        update_mgrad(m, d, &mut c, true);
        done = flg_gradient && (0.5 * c.scale * dotgm(&c)).max(0.0) < m.opt.tolerance;
    }
    if !done {
        c.search = c.mgrad.iter().map(|x| -x).collect();
    }
    let mut iter = 0;
    let (mut gradold, mut mgradold) = (vec![0.0; nv], vec![0.0; nv]);
    while !done && iter < m.opt.iterations {
        let (alpha, improvement) = search(m, d, &mut c);
        if alpha == 0.0 {
            break;
        }
        for i in 0..nv {
            c.qacc[i] += alpha * c.search[i];
            c.ma[i] += alpha * c.mv[i];
        }
        for i in 0..nefc {
            c.jaref[i] += alpha * c.jv[i];
        }
        if !newton {
            gradold.copy_from_slice(&c.grad);
            mgradold.copy_from_slice(&c.mgrad);
        }
        let oldstate = d.efc_state.clone();
        update_constraint(m, d, &mut c, newton && elliptic);
        if newton {
            hessian_incremental(d, &mut c, &oldstate);
        }
        update_grad(d, &mut c);
        update_mgrad(m, d, &mut c, newton);
        let improvement = c.scale * improvement;
        let gradient = c.scale * gnorm(&c);
        let decrement = if newton {
            (0.5 * c.scale * dotgm(&c)).max(0.0)
        } else {
            0.0
        };
        iter += 1;
        if (improvement > 0.0 && improvement < m.opt.tolerance)
            || gradient < m.opt.tolerance
            || (newton && decrement < m.opt.tolerance)
        {
            break;
        }
        if newton {
            c.search = c.mgrad.iter().map(|x| -x).collect();
        } else {
            // Hager-Zhang conjugate direction.
            let y: Vec<f64> = (0..nv).map(|i| c.grad[i] - gradold[i]).collect();
            let my: Vec<f64> = (0..nv).map(|i| c.mgrad[i] - mgradold[i]).collect();
            let d_dot_y = mj_dot(&c.search, &y, nv);
            let beta = if d_dot_y < MINVAL {
                0.0
            } else {
                let y_my = mj_dot(&y, &my, nv);
                let y_mg = mj_dot(&y, &c.mgrad, nv);
                let d_g = mj_dot(&c.search, &c.grad, nv);
                let bhz = (y_mg - 2.0 * (y_my / d_dot_y) * d_g) / d_dot_y;
                let dn = mj_norm(&c.search);
                let gn = gnorm(&c);
                let eta_k = -1.0 / (dn * 0.01f64.min(gn)).max(MINVAL);
                eta_k.max(bhz)
            };
            for i in 0..nv {
                c.search[i] = -c.mgrad[i] + beta * c.search[i];
            }
        }
    }
    d.solver_niter = iter;
    d.qacc = c.qacc;
}

/// `A·R = Y·Yᵀ + R` with `Y = J·L⁻ᵀ·D^-½` (`mj_makeY`, `mj_makeAR`,
/// dense), the dual's matrix, in MuJoCo's order.
fn ar_matrix(m: &Model, d: &Data) -> Vec<f64> {
    let _ = m;
    let (nv, n) = (d.qacc.len(), d.efc_pos.len());
    let sqrt_inv_d: Vec<f64> = (0..nv).map(|i| 1.0 / d.qld[i * nv + i].sqrt()).collect();
    // Y = backsubM2(Jᵀ)ᵀ, a row at a time.
    let mut y = d.efc_j.clone();
    for r in 0..n {
        let x = &mut y[r * nv..(r + 1) * nv];
        for i in (1..nv).rev() {
            if d.m_rows[i].is_empty() {
                continue;
            }
            let xi = x[i];
            if xi != 0.0 {
                for &c in &d.m_rows[i] {
                    x[c] -= d.qld[i * nv + c] * xi;
                }
            }
        }
        for i in 0..nv {
            x[i] *= sqrt_inv_d[i];
        }
    }
    // AR = Y·Yᵀ (`mju_sqrMatTD` on Yᵀ), symmetric, plus R.
    let mut ar = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..nv {
            let tmp = y[i * nv + j];
            if tmp == 0.0 {
                continue;
            }
            for k in 0..=i {
                ar[i * n + k] += y[k * nv + j] * tmp;
            }
        }
    }
    for i in 0..n {
        for j in i + 1..n {
            ar[i * n + j] = ar[j * n + i];
        }
    }
    for r in 0..n {
        ar[r * (n + 1)] += d.efc_r[r];
    }
    ar
}

/// The dual residual of rows `i..i+dim` (`residual`): `b + AR·f`, less
/// `R·f` when asked.
fn residual(d: &Data, ar: &[f64], force: &[f64], i: usize, dim: usize, sub_r: bool) -> [f64; 6] {
    let n = force.len();
    let mut res = [0.0; 6];
    for j in 0..dim {
        res[j] = d.efc_b[i + j] + mj_dot(&ar[(i + j) * n..], force, n);
    }
    if sub_r {
        for j in 0..dim {
            res[j] -= d.efc_r[i + j] * force[i + j];
        }
    }
    res
}

/// The `dim × dim` block of AR at `start` (`extractBlock`), less R with
/// the diagonal kept above 1e-10 when asked.
fn extract_block(d: &Data, ar: &[f64], start: usize, dim: usize, sub_r: bool) -> Vec<f64> {
    let n = d.efc_pos.len();
    let mut ac = vec![0.0; dim * dim];
    for j in 0..dim {
        ac[j * dim..(j + 1) * dim]
            .copy_from_slice(&ar[(start + j) * n + start..(start + j) * n + start + dim]);
    }
    if sub_r {
        for j in 0..dim {
            ac[j * (dim + 1)] -= d.efc_r[start + j];
            ac[j * (dim + 1)] = ac[j * (dim + 1)].max(1e-10);
        }
    }
    ac
}

/// `v₁ᵀ·A·v₂` (`mju_mulVecMatVec`).
fn mul_vec_mat_vec(v1: &[f64], a: &[f64], v2: &[f64], n: usize) -> f64 {
    let mut res = 0.0;
    for i in 0..n {
        res += v1[i] * mj_dot(&a[i * n..], v2, n);
    }
    res
}

/// The cost change of a block update (`costChange`); restored, and zero,
/// when the cost rose.
fn cost_change(a: &[f64], force: &mut [f64], old: &[f64], res: &[f64], dim: usize) -> f64 {
    let mut change = if dim == 1 {
        let delta = force[0] - old[0];
        0.5 * delta * delta * a[0] + delta * res[0]
    } else {
        let delta: Vec<f64> = (0..dim).map(|k| force[k] - old[k]).collect();
        0.5 * mul_vec_mat_vec(&delta, a, &delta, dim) + mj_dot(&delta, res, dim)
    };
    if change > 1e-10 {
        force[..dim].copy_from_slice(&old[..dim]);
        change = 0.0;
    }
    change
}

/// MuJoCo's PCG32 generator, for the sweep's shuffled order.
struct Pcg32 {
    state: u64,
    inc: u64,
}

impl Pcg32 {
    fn next(&mut self) -> u32 {
        let old = self.state;
        self.state = old
            .wrapping_mul(6364136223846793005)
            .wrapping_add(self.inc | 1);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }
}

/// `min ½xᵀAx + xᵀb` subject to `Σ (xᵢ/dᵢ)² ≤ r²`, by Newton on the
/// multiplier (MuJoCo's `mju_QCQP2/3`); whether the constraint is active.
fn qcqp(res: &mut [f64], a_in: &[f64], b_in: &[f64], dd: &[f64], r: f64) -> bool {
    let n = b_in.len();
    let b: Vec<f64> = (0..n).map(|i| b_in[i] * dd[i]).collect();
    let a: Vec<f64> = (0..n * n)
        .map(|k| a_in[k] * dd[k / n] * dd[k % n])
        .collect();
    let mut la = 0.0;
    let mut v = vec![0.0; n];
    for _ in 0..20 {
        let mut m = a.clone();
        for i in 0..n {
            m[i * n + i] += la;
        }
        // P = (A + λ)⁻¹, by Gauss-Jordan; MuJoCo's determinant guard.
        let det = det_small(&m, n);
        if det < 1e-10 {
            res.iter_mut().for_each(|x| *x = 0.0);
            return false;
        }
        let p = invert_small(&m, n);
        for i in 0..n {
            v[i] = -(0..n).map(|j| p[i * n + j] * b[j]).sum::<f64>();
        }
        let val: f64 = v.iter().map(|x| x * x).sum::<f64>() - r * r;
        if val < 1e-10 {
            break;
        }
        let mut pv = 0.0;
        for i in 0..n {
            for j in 0..n {
                pv += v[i] * p[i * n + j] * v[j];
            }
        }
        let delta = val / (2.0 * pv);
        if delta < 1e-10 {
            break;
        }
        la += delta;
    }
    for i in 0..n {
        res[i] = v[i] * dd[i];
    }
    la != 0.0
}

fn det_small(m: &[f64], n: usize) -> f64 {
    match n {
        1 => m[0],
        2 => m[0] * m[3] - m[1] * m[2],
        3 => {
            m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
                + m[2] * (m[3] * m[7] - m[4] * m[6])
        }
        _ => {
            let mut a = m.to_vec();
            let mut det = 1.0;
            for c in 0..n {
                let p = (c..n)
                    .max_by(|&i, &j| a[i * n + c].abs().total_cmp(&a[j * n + c].abs()))
                    .unwrap();
                if a[p * n + c] == 0.0 {
                    return 0.0;
                }
                if p != c {
                    for k in 0..n {
                        a.swap(c * n + k, p * n + k);
                    }
                    det = -det;
                }
                det *= a[c * n + c];
                for r in c + 1..n {
                    let f = a[r * n + c] / a[c * n + c];
                    for k in c..n {
                        a[r * n + k] -= f * a[c * n + k];
                    }
                }
            }
            det
        }
    }
}

fn invert_small(m: &[f64], n: usize) -> Vec<f64> {
    let mut a = m.to_vec();
    let mut inv = vec![0.0; n * n];
    for i in 0..n {
        inv[i * n + i] = 1.0;
    }
    for c in 0..n {
        let p = (c..n)
            .max_by(|&i, &j| a[i * n + c].abs().total_cmp(&a[j * n + c].abs()))
            .unwrap();
        for k in 0..n {
            a.swap(c * n + k, p * n + k);
            inv.swap(c * n + k, p * n + k);
        }
        let d = a[c * n + c];
        for k in 0..n {
            a[c * n + k] /= d;
            inv[c * n + k] /= d;
        }
        for r in 0..n {
            if r != c {
                let f = a[r * n + c];
                for k in 0..n {
                    a[r * n + k] -= f * a[c * n + k];
                    inv[r * n + k] -= f * inv[c * n + k];
                }
            }
        }
    }
    inv
}

/// Scale friction onto the ellipsoid `Σ fⱼ²/μⱼ² ≤ normal²` — always, or
/// only from outside when `feasible`.
fn project_ellipsoid(friction: &mut [f64], normal: f64, mu: &[f64], feasible: bool) {
    let s: f64 = friction.iter().zip(mu).map(|(f, m)| f * f / (m * m)).sum();
    let n2 = normal * normal;
    if !feasible || s > n2 {
        let scl = (n2 / s.max(MINVAL)).sqrt();
        friction.iter_mut().for_each(|f| *f *= scl);
    }
}

fn project_cone(force: &mut [f64], mu: &[f64], elliptic: bool) {
    if elliptic {
        if force[0] < 0.0 {
            force.iter_mut().for_each(|f| *f = 0.0);
        } else {
            let n = force[0];
            project_ellipsoid(&mut force[1..], n, mu, true);
        }
    } else if force[0] < 0.0 {
        force[0] = 0.0;
    }
}

/// MuJoCo's projected Gauss-Seidel on the dual (`solPGS`): shuffled
/// sweeps with Nesterov momentum and restarts, elliptic cones by a ray
/// update then a QCQP for the friction.
fn pgs(m: &Model, d: &mut Data) {
    let n = d.efc_pos.len();
    let ar = ar_matrix(m, d);
    let (ne, nf) = (d.ne, d.nf);
    let floss = d.efc_frictionloss.clone();
    let arinv: Vec<f64> = (0..n).map(|i| 1.0 / ar[i * n + i]).collect();
    // Scaled by the whole model's dofs, island or not.
    let scale = 1.0 / (m.meaninertia * m.nv.max(1) as f64);
    let mut blocks = Vec::new();
    let mut c = 0;
    while c < n {
        blocks.push(c);
        c += if d.efc_type[c] == EfcType::ContactElliptic {
            d.contacts[d.efc_id[c]].dim
        } else {
            1
        };
    }
    let dim_of = |d: &Data, i: usize| {
        if d.efc_type[i] == EfcType::ContactElliptic {
            d.contacts[d.efc_id[i]].dim
        } else {
            1
        }
    };
    let mut rng = Pcg32 { state: 0, inc: 1 };
    rng.next();
    let mut force = d.efc_force.clone();
    let mut prev = force.clone();
    let mut momentum = force.clone();
    let mut nest_k: i64 = 0;
    let mut iter = 0;
    while iter < m.opt.iterations {
        let beta = if iter > 0 {
            (nest_k - 1) as f64 / (nest_k + 2) as f64
        } else {
            0.0
        };
        if beta > 0.0 {
            for i in 0..n {
                let save = force[i];
                force[i] += beta * (force[i] - prev[i]);
                prev[i] = save;
            }
            for i in ne..ne + nf {
                force[i] = force[i].clamp(-floss[i], floss[i]);
            }
            let mut i = ne + nf;
            while i < n {
                let dim = dim_of(d, i);
                let elliptic = d.efc_type[i] == EfcType::ContactElliptic;
                let mu = d.contacts[d.efc_id[i]].friction;
                project_cone(
                    &mut force[i..i + dim],
                    &mu[..dim.saturating_sub(1)],
                    elliptic,
                );
                i += dim;
            }
        } else {
            prev.copy_from_slice(&force);
        }
        momentum.copy_from_slice(&force);
        let mut improvement = 0.0;
        for k in (1..blocks.len()).rev() {
            let j = (rng.next() as usize) % (k + 1);
            blocks.swap(k, j);
        }
        for &i in &blocks {
            let dim = dim_of(d, i);
            let res = residual(d, &ar, &force, i, dim, false);
            let old: Vec<f64> = force[i..i + dim].to_vec();
            let mut athis = vec![0.0; 36];
            if d.efc_type[i] != EfcType::ContactElliptic {
                force[i] -= res[0] * arinv[i];
                if i >= ne && i < ne + nf {
                    force[i] = force[i].clamp(-floss[i], floss[i]);
                } else if i >= ne + nf && force[i] < 0.0 {
                    force[i] = 0.0;
                }
            } else {
                let mu = d.contacts[d.efc_id[i]].friction;
                athis[..dim * dim].copy_from_slice(&extract_block(d, &ar, i, dim, false));
                if force[i] < MINVAL {
                    force[i] -= res[0] * arinv[i];
                    if force[i] < 0.0 {
                        force[i] = 0.0;
                    }
                    for j in 1..dim {
                        force[i + j] = 0.0;
                    }
                } else {
                    // Ray update along the current force.
                    let v: Vec<f64> = force[i..i + dim].to_vec();
                    let v1: Vec<f64> = (0..dim)
                        .map(|r| mj_dot(&athis[r * dim..], &v, dim))
                        .collect();
                    let denom = mj_dot(&v, &v1, dim);
                    if denom >= MINVAL {
                        let mut x = -mj_dot(&v, &res, dim) / denom;
                        if force[i] + x * v[0] < 0.0 {
                            x = -v[0] / force[i];
                        }
                        for j in 0..dim {
                            force[i + j] += x * v[j];
                        }
                    }
                }
                let k = dim - 1;
                let mut ac = vec![0.0; k * k];
                let mut bc: Vec<f64> = res[1..dim].to_vec();
                for j in 0..k {
                    for l in 0..k {
                        ac[j * k + l] = athis[(j + 1) * dim + 1 + l];
                    }
                    bc[j] -= mj_dot(&ac[j * k..], &old[1..], k);
                    bc[j] += athis[(j + 1) * dim] * (force[i] - old[0]);
                }
                if force[i] < MINVAL {
                    for j in 1..dim {
                        force[i + j] = 0.0;
                    }
                } else {
                    let mut v = vec![0.0; k];
                    if qcqp(&mut v, &ac, &bc, &mu[..k], force[i]) {
                        project_ellipsoid(&mut v, force[i], &mu[..k], false);
                    }
                    force[i + 1..i + dim].copy_from_slice(&v);
                }
            }
            if dim == 1 {
                athis[0] = 1.0 / arinv[i];
            }
            improvement -= cost_change(&athis, &mut force[i..i + dim], &old, &res, dim);
        }
        improvement *= scale;
        let restart = iter > 0
            && (0..n)
                .map(|i| (force[i] - momentum[i]) * (momentum[i] - prev[i]))
                .sum::<f64>()
                < 0.0;
        if restart {
            nest_k = 0;
        } else {
            nest_k += 1;
        }
        iter += 1;
        if improvement < m.opt.tolerance {
            break;
        }
    }
    // The caller maps the forces to joint space (`dualFinish`).
    d.efc_force = force;
    d.solver_niter = iter;
}

/// MuJoCo's no-slip pass (`solNoSlip`): the friction rows re-solved on
/// the dual without regularization, normal forces held — dry friction by
/// clamping, pyramid edge pairs by their split, elliptic friction by its
/// QCQP.
fn noslip(m: &Model, d: &mut Data) {
    let n = d.efc_pos.len();
    let (ne, nf) = (d.ne, d.nf);
    let ar = ar_matrix(m, d);
    let arinv: Vec<f64> = (0..n)
        .map(|i| 1.0 / (ar[i * (n + 1)] - d.efc_r[i]).max(MINVAL))
        .collect();
    let scale = 1.0 / (m.meaninertia * m.nv.max(1) as f64);
    let floss = d.efc_frictionloss.clone();
    let mut force = d.efc_force.clone();
    let mut iter = 0;
    while iter < m.opt.noslip_iterations {
        let mut improvement = 0.0;
        if iter == 0 {
            for i in 0..n {
                improvement += 0.5 * force[i] * force[i] * d.efc_r[i];
            }
        }
        for i in ne..ne + nf {
            let res = residual(d, &ar, &force, i, 1, true);
            let old = force[i];
            force[i] -= res[0] * arinv[i];
            if force[i] < -floss[i] {
                force[i] = -floss[i];
            } else if force[i] > floss[i] {
                force[i] = floss[i];
            }
            let delta = force[i] - old;
            improvement -= 0.5 * delta * delta / arinv[i] + delta * res[0];
        }
        let mut c = ne + nf;
        while c < n {
            let i = c;
            match d.efc_type[i] {
                EfcType::ContactPyramidal => {
                    let dim = d.contacts[d.efc_id[i]].dim;
                    let mut j = i;
                    while j < i + 2 * (dim - 1) {
                        let res = residual(d, &ar, &force, j, 2, true);
                        let old = [force[j], force[j + 1]];
                        let ac = extract_block(d, &ar, j, 2, true);
                        let mut bc = [res[0], res[1]];
                        for k in 0..2 {
                            bc[k] -= mj_dot(&ac[k * 2..], &old, 2);
                        }
                        let mid = 0.5 * (force[j] + force[j + 1]);
                        let k1 = ac[0] + ac[3] - ac[1] - ac[2];
                        let k0 = mid * (ac[0] - ac[3]) + bc[0] - bc[1];
                        if k1 < MINVAL {
                            force[j] = mid;
                            force[j + 1] = mid;
                        } else {
                            let y = -k0 / k1;
                            if y < -mid {
                                force[j] = 0.0;
                                force[j + 1] = 2.0 * mid;
                            } else if y > mid {
                                force[j] = 2.0 * mid;
                                force[j + 1] = 0.0;
                            } else {
                                force[j] = mid + y;
                                force[j + 1] = mid - y;
                            }
                        }
                        improvement -= cost_change(&ac, &mut force[j..j + 2], &old, &res, 2);
                        j += 2;
                    }
                    c += 2 * (dim - 1);
                }
                EfcType::ContactElliptic => {
                    let con = &d.contacts[d.efc_id[i]];
                    let (dim, mu) = (con.dim, con.friction);
                    let k = dim - 1;
                    let res = residual(d, &ar, &force, i + 1, k, true);
                    let old: Vec<f64> = force[i + 1..i + dim].to_vec();
                    let ac = extract_block(d, &ar, i + 1, k, true);
                    let mut bc: Vec<f64> = res[..k].to_vec();
                    for j in 0..k {
                        bc[j] -= mj_dot(&ac[j * k..], &old, k);
                    }
                    if force[i] < MINVAL {
                        for j in 1..dim {
                            force[i + j] = 0.0;
                        }
                    } else {
                        let mut v = vec![0.0; k];
                        if qcqp(&mut v, &ac, &bc, &mu[..k], force[i]) {
                            project_ellipsoid(&mut v, force[i], &mu[..k], false);
                        }
                        force[i + 1..i + dim].copy_from_slice(&v);
                    }
                    improvement -= cost_change(&ac, &mut force[i + 1..i + dim], &old, &res, k);
                    c += dim;
                }
                _ => c += 1,
            }
        }
        improvement *= scale;
        iter += 1;
        if improvement < m.opt.noslip_tolerance {
            break;
        }
    }
    // The caller maps the forces to joint space (`dualFinish`).
    d.efc_force = force;
}
