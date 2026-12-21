//! MuJoCo's constraint solvers (`engine_solver.c`): the primal problem
//! `min ½‖qacc − qacc_smooth‖²_M + s(J·qacc − aref)` by Newton's method or
//! conjugate gradients, with MuJoCo's exact line search; and the dual
//! problem by projected Gauss-Seidel.

use super::constraint::{self, EfcState, EfcType};
use super::efm::Skip;
use super::math::*;
use super::model::*;
use super::{island, smooth, Data};
use threers::loaders::robot::SolverKind;

/// Solve for `qacc` and the constraint forces (`mj_fwdConstraint`): over
/// each constraint island on its own, as MuJoCo does unless islands are
/// off, else over everything at once.
pub fn fwd_constraint(m: &Model, d: &mut Data) {
    let islands = island::find(m, d);
    solve_constraint(m, d, islands, super::ipc::is_ipc(m));
}

/// The same over everything at once, the dofs outside of `islands` keeping
/// their smooth acceleration at the start: IPC's, whose contacts' rows come
/// after the islands are found.
pub fn fwd_constraint_whole(m: &Model, d: &mut Data, islands: Option<&island::Islands>) {
    solve_constraint(m, d, islands.cloned(), true);
}

fn solve_constraint(m: &Model, d: &mut Data, islands: Option<island::Islands>, whole: bool) {
    let nv = m.nv;
    d.qfrc_constraint = vec![0.0; nv];
    super::tendon::refresh_tref(m, d);
    let nefc = d.efc_pos.len();
    if nefc == 0 {
        d.qacc = d.qacc_smooth.clone();
        d.solver_niter = 0;
        d.islands = None;
        super::efm::gyro(m, d);
        return;
    }
    d.islands = islands.clone();
    if d.efm.as_ref().is_some_and(|e| e.skip != Skip::None) {
        // No smooth acceleration to weigh the last step's against.
        d.efc_b = vec![0.0; nefc];
        d.qacc = d.qacc_warmstart.clone();
        if d.efm.as_ref().is_some_and(|e| e.skip == Skip::Constrained) {
            unconstrained_smooth(d, islands.as_ref(), false);
        }
        if super::sleep::filtering(m, d) {
            for k in (0..nv).filter(|&k| !d.tree_awake[m.dof_treeid[k]]) {
                d.qacc[k] = 0.0;
            }
        }
    } else {
        let jas = constraint::mul_jac(d, nv, &d.qacc_smooth);
        d.efc_b = (0..nefc).map(|i| jas[i] - d.efc_aref[i]).collect();
        warmstart(m, d, islands.as_ref(), whole || super::efm::monolithic(d));
    }
    // Cloths under the discrete integrator are solved all at once, after
    // the island-aware warm start.
    match islands.filter(|_| !whole && !super::efm::monolithic(d)) {
        Some(isl) => {
            if m.opt.solver == SolverKind::Newton {
                super::efm::ensure_chol(m, d);
            }
            d.solver_niter = 0;
            for (dofs, rows) in isl.dofs.iter().zip(&isl.efcs).filter(|x| !x.1.is_empty()) {
                let mut s = island::restrict(d, nv, dofs, rows);
                // (The island's own dofs, for the solver's dof blocks.)
                s.islands = Some(island::Islands {
                    dofs: vec![dofs.clone()],
                    efcs: vec![rows.clone()],
                });
                match m.opt.solver {
                    SolverKind::Newton => primal(m, &mut s, true, true),
                    SolverKind::CG => primal(m, &mut s, false, true),
                    SolverKind::PGS => pgs(m, &mut s, Some((rows, nefc))),
                }
                if dual_noslip(m) {
                    noslip(m, &mut s, Some((rows, nefc)));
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
                SolverKind::PGS => pgs(m, d, None),
            }
            if dual_noslip(m) {
                noslip(m, d, None);
            }
        }
    }
    if m.opt.solver == SolverKind::PGS || dual_noslip(m) {
        dual_finish(m, d);
    }
    super::efm::gyro(m, d);
    // (Sleeping dofs keep whatever acceleration they were given; the
    // integrator passes them by.)
}

/// Whether the no-slip pass runs on the dual after the solver: Newton and
/// CG take it in themselves under the `primalnoslip` flag.
fn dual_noslip(m: &Model) -> bool {
    m.opt.noslip_iterations > 0 && (m.opt.solver == SolverKind::PGS || !m.opt.primalnoslip)
}

/// The dual solvers' forces in joint space (`dualFinish`).
fn dual_finish(m: &Model, d: &mut Data) {
    let nv = m.nv;
    d.qfrc_constraint = constraint::mul_jac_t(d, nv, &d.efc_force);
    let mut x = super::efm::solve(m, d, &d.qfrc_constraint);
    for k in 0..nv {
        x[k] += d.qacc_smooth[k];
    }
    d.qacc = x;
}

/// `M · v` over the problem's own dofs.
fn mul_m(d: &Data, v: &[f64]) -> Vec<f64> {
    smooth::mul_sym(&d.m, &d.m_rows, v)
}

fn warmstart(m: &Model, d: &mut Data, islands: Option<&island::Islands>, whole: bool) {
    let nv = m.nv;
    if !m.opt.warmstart {
        d.qacc = d.qacc_smooth.clone();
        d.efc_force.iter_mut().for_each(|x| *x = 0.0);
        return;
    }
    d.qacc = d.qacc_warmstart.clone();
    let jaw = constraint::mul_jac(d, nv, &d.qacc_warmstart);
    let jar: Vec<f64> = (0..jaw.len()).map(|i| jaw[i] - d.efc_aref[i]).collect();
    let mut cost_warm = constraint::update(d, &jar);
    if m.opt.solver == SolverKind::PGS {
        // The dual cost of the warm forces; zero if better.
        let f = d.efc_force.clone();
        let ar = ar_matrix(d);
        let n = f.len();
        let mut c = (0..n).map(|i| f[i] * d.efc_b[i]).sum::<f64>();
        for i in 0..n {
            c += 0.5 * f[i] * (0..n).map(|j| ar[i * n + j] * f[j]).sum::<f64>();
        }
        if c > 0.0 {
            d.efc_force.iter_mut().for_each(|x| *x = 0.0);
        }
        unconstrained_smooth(d, islands, whole);
        return;
    }
    // The Gauss cost of the warm start: half its distance from the smooth
    // acceleration squared, in the metric.
    let da: Vec<f64> = (0..nv)
        .map(|i| d.qacc_warmstart[i] - d.qacc_smooth[i])
        .collect();
    let mut mda = mul_m(d, &da);
    if d.efm.is_some() {
        super::efm::mul_add(d, &mut mda, &da);
    }
    cost_warm += mj_dot(&da, &mda, nv) / 2.0;
    let b = d.efc_b.clone();
    let cost_smooth = constraint::update(d, &b);
    if cost_warm > cost_smooth {
        d.qacc = d.qacc_smooth.clone();
    }
    unconstrained_smooth(d, islands, whole);
}

/// With islands, dofs no constraint reaches keep their smooth acceleration
/// (the metric can couple trees into an island without one, which is solved
/// with the others when everything is at once).
fn unconstrained_smooth(d: &mut Data, islands: Option<&island::Islands>, whole: bool) {
    if let Some(isl) = islands {
        let mut constrained = vec![false; d.qacc.len()];
        for (dofs, rows) in isl.dofs.iter().zip(&isl.efcs) {
            for &k in dofs.iter().filter(|_| whole || !rows.is_empty()) {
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
    /// The first elliptic contact row (`efc_cone_start`), the runs from
    /// there on, and the batched contacts' quantities in their order.
    cone_start: usize,
    cone_runs: Vec<ConeRun>,
    cone4: Vec<Cone4>,
    /// The search vector's length (`snorm`).
    snorm: f64,
    scale: f64,
    /// Newton: the Hessian `M + Jᵀ·D·J`'s Cholesky factor over the
    /// quadratic rows, and the factor with the cones' Hessians in it when
    /// any row is in a cone. Sparse, `l` is the Hessian itself; dense, it
    /// is kept apart in `h` when there are elliptic contacts.
    l: Vec<f64>,
    lcone: Vec<f64>,
    h: Option<Vec<f64>>,
    ncone: usize,
    /// Whether the cones go into the Hessian before it is factored rather
    /// than into its factor (`cone_fold`), until a state changes.
    cone_fold: Option<bool>,
    /// What a factorization costs (`Lflops`).
    lflops: usize,
    /// The discrete integrator's metric is on (`flg_metric`): its
    /// preconditioner, what it adds to Newton's Hessian, lower triangle by rows, and the smooth force
    /// shifted by `c`.
    metric: bool,
    prec: super::efm::Prec,
    s: Vec<Vec<(usize, f64)>>,
    qfrc_smooth: Vec<f64>,
    /// Sparse (from 60 dofs): the Hessian's pattern by rows and MuJoCo's
    /// reverse Cholesky factor of it; `lcone` then holds that factor's
    /// values with the cones added.
    hrows: Vec<Vec<usize>>,
    sp: Option<super::sparse::Factor>,
    /// H has had rows taken out since it was built, how many, and whether
    /// the factor matches H.
    hdirty: bool,
    ndowndate: usize,
    lvalid: bool,
    /// Sparse Newton: the dof order the Hessian is factored in when it is
    /// not the natural one (`perm[dof]` its place), and each row's columns
    /// in that order, ascending, with the dofs they stand for.
    perm: Option<Vec<usize>>,
    pcols: Vec<Vec<usize>>,
    psrc: Vec<Vec<usize>>,
}

/// `Jᵀ·x` over the problem's rows.
fn mul_jt(d: &Data, nv: usize, x: &[f64]) -> Vec<f64> {
    if d.efc_cols.is_empty() {
        return constraint::mul_jac_t(d, nv, x);
    }
    // Sparse: each dof's column of `J` dotted with `x` (`JT`).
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
            mj_dot_sparse(&vals, x, rows)
        })
        .collect()
}

fn update_constraint(d: &mut Data, c: &mut Ctx) {
    let nv = c.nv;
    constraint::update(d, &c.jaref);
    d.qfrc_constraint = mul_jt(d, nv, &d.efc_force);
    c.ncone = d.efc_state.iter().filter(|s| **s == EfcState::Cone).count();
    let mut gauss = 0.0;
    // (Without a smooth acceleration the cost is up to a constant.)
    let from_smooth = !d.efm.as_ref().is_some_and(|e| e.skip != Skip::None);
    for i in (0..nv).take_while(|_| from_smooth) {
        gauss += 0.5 * (c.ma[i] - c.qfrc_smooth[i]) * (c.qacc[i] - d.qacc_smooth[i]);
    }
    c.quad_gauss[0] = gauss;
}

fn update_grad(d: &Data, c: &mut Ctx) {
    for i in 0..c.nv {
        c.grad[i] = c.ma[i] - c.qfrc_smooth[i] - d.qfrc_constraint[i];
    }
}

/// Sets `c.mgrad`.
fn update_mgrad(d: &Data, c: &mut Ctx, newton: bool) {
    if newton {
        if let Some(f) = &c.sp {
            let l = if c.ncone > 0 { &c.lcone } else { &f.l };
            if let Some(perm) = &c.perm {
                let mut buf = vec![0.0; c.nv];
                for i in 0..c.nv {
                    buf[perm[i]] = c.grad[i];
                }
                let x = f.solve(l, &buf);
                c.mgrad = (0..c.nv).map(|i| x[perm[i]]).collect();
            } else {
                c.mgrad = f.solve(l, &c.grad);
            }
            return;
        }
        let l = if c.ncone > 0 { &c.lcone } else { &c.l };
        c.mgrad = chol_solve(l, &c.grad, c.nv);
    } else {
        c.mgrad = c.prec.apply(d, &c.grad);
    }
}

/// `H = M + Jᵀ·D·J` over the quadratic rows, lower triangle
/// (`MakeHessian`, dense): `Jᵀ·D·J` first, row by row, then `M`.
fn make_hessian(m: &Model, d: &Data, c: &mut Ctx) {
    let (nv, n) = (c.nv, c.nefc);
    if c.metric && c.s.is_empty() {
        c.s = super::efm::lower(d, false);
    }
    // Sparse: the dof order (`primalTryReorder`), once per solve.
    let first = !d.efc_cols.is_empty() && c.sp.is_none();
    if first {
        c.perm = try_reorder(m, d, c);
        c.pcols = Vec::with_capacity(n);
        c.psrc = Vec::with_capacity(n);
        for cols in &d.efc_cols {
            let mut pairs: Vec<(usize, usize)> = cols
                .iter()
                .map(|&k| (c.perm.as_ref().map_or(k, |p| p[k]), k))
                .collect();
            pairs.sort_unstable();
            c.pcols.push(pairs.iter().map(|x| x.0).collect());
            c.psrc.push(pairs.iter().map(|x| x.1).collect());
        }
    }
    let at = |k: usize| c.perm.as_ref().map_or(k, |p| p[k]);
    let mut l = vec![0.0; nv * nv];
    let mut row = vec![0.0; nv];
    let has_cone = c.cone_start < n || d.efc_type.contains(&EfcType::FrictionCapstan);
    for j in 0..n {
        let w = if d.efc_state[j] == EfcState::Quadratic {
            d.efc_d[j]
        } else {
            0.0
        };
        if w == 0.0 {
            continue;
        }
        if c.perm.is_some() {
            for k in 0..nv {
                row[at(k)] = d.efc_j[j * nv + k];
            }
        } else {
            row.copy_from_slice(&d.efc_j[j * nv..(j + 1) * nv]);
        }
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
            let (a, b) = (at(i).max(at(k)), at(i).min(at(k)));
            l[a * nv + b] += d.m[i * nv + k];
        }
        l[at(i) * nv + at(i)] += d.m[i * nv + i];
    }
    for (i, row) in c.s.iter().enumerate() {
        for &(k, v) in row {
            l[at(i).max(at(k)) * nv + at(i).min(at(k))] += v;
        }
    }
    if d.efc_cols.is_empty() && has_cone {
        c.h = Some(l);
    } else {
        c.l = l;
    }
    c.lflops = nv * (nv + 1) * (2 * nv + 1) / 6;
    if first {
        let mut m_rows: Vec<Vec<usize>> = vec![Vec::new(); nv];
        for i in 0..nv {
            for &k in &d.m_rows[i] {
                let (a, b) = (at(i).max(at(k)), at(i).min(at(k)));
                m_rows[a].push(b);
            }
        }
        for (i, row) in c.s.iter().enumerate() {
            for &(k, _) in row {
                m_rows[at(i).max(at(k))].push(at(i).min(at(k)));
            }
        }
        c.hrows = super::sparse::hessian_pattern(nv, &c.pcols, &m_rows);
        c.sp = Some(super::sparse::Factor::symbolic(&super::sparse::upper_of(
            &c.hrows,
        )));
    }
    if let Some(f) = &c.sp {
        c.lflops = f.lflops;
    }
}

/// `primalTryReorder`: with flexes in the model, a large enough problem
/// and enough rows, the dofs are grouped into blocks of up to three of one
/// body and the blocks put in minimum-degree order; the order is taken
/// when it saves enough of the factorization. (The order seeded from the
/// model's static one, `efmC_perm`, belongs to the implicit metric, which
/// this engine does not build.)
fn try_reorder(m: &Model, d: &Data, c: &Ctx) -> Option<Vec<usize>> {
    const MINNV: usize = 64;
    const MAXBLK: usize = 8192;
    const MINFLOP: i64 = 50000;
    const MINSAVE: i64 = 25000;
    let (nv, nefc) = (c.nv, c.nefc);
    if m.flexes.is_empty()
        || nv < MINNV
        || nv > 3 * MAXBLK
        || (c.s.iter().all(|r| r.is_empty()) && nefc < 16)
    {
        return None;
    }
    // The body of each of the problem's dofs.
    let mut jnt_of = vec![0usize; m.nv];
    {
        let mut starts: Vec<(usize, usize)> = m.joints.iter().map(|j| (j.dofadr, j.body)).collect();
        starts.sort_unstable();
        let mut s = 0;
        for (k, b) in jnt_of.iter_mut().enumerate() {
            while s + 1 < starts.len() && starts[s + 1].0 <= k {
                s += 1;
            }
            *b = starts[s].1;
        }
    }
    let global: Vec<usize> = match &d.islands {
        Some(isl) if nv < m.nv => isl.dofs[0].clone(),
        _ => (0..nv).collect(),
    };
    let body = |i: usize| jnt_of[global[i]];
    // `primalDofBlocks`.
    let (mut bstart, mut bsz, mut dof2blk) = (Vec::new(), Vec::new(), vec![0usize; nv]);
    let mut i = 0;
    while i < nv {
        let mut s = 1;
        while s < 3 && i + s < nv && body(i + s) == body(i) {
            s += 1;
        }
        for a in 0..s {
            dof2blk[i + a] = bstart.len();
        }
        bstart.push(i);
        bsz.push(s);
        i += s;
    }
    let nb = bstart.len();
    if nb <= 4 || nb > MAXBLK {
        return None;
    }
    let words = nb.div_ceil(64);
    let mut adj = vec![0u64; nb * words];
    // The blocks M couples, the metric's terms, and those each row of J does.
    for r in 0..nv {
        let br = dof2blk[r];
        let s =
            c.s.get(r)
                .into_iter()
                .flatten()
                .map(|x| x.0)
                .filter(|&k| k < r);
        for cc in d.m_rows[r].iter().copied().chain(s) {
            let bc = dof2blk[cc];
            if bc != br {
                adj[br * words + (bc >> 6)] |= 1u64 << (bc & 63);
                adj[bc * words + (br >> 6)] |= 1u64 << (br & 63);
            }
        }
    }
    // Whether a constraint, other than an equality of two blocks, couples
    // some the metric does not.
    let mut dynamic = false;
    for (i, cols) in d.efc_cols.iter().enumerate() {
        let mut row_blks: Vec<usize> = Vec::new();
        for &k in cols {
            let b = dof2blk[k];
            if row_blks.last() != Some(&b) {
                row_blks.push(b);
            }
        }
        let k = row_blks.len();
        if k > 1 {
            let check_new = i >= c.ne || k > 2;
            dynamic |= check_new && k > 16;
            if k <= 16 {
                for a in 0..k {
                    let ba = row_blks[a];
                    for &bc in &row_blks[a + 1..] {
                        dynamic |= check_new && adj[ba * words + (bc >> 6)] >> (bc & 63) & 1 == 0;
                        adj[ba * words + (bc >> 6)] |= 1u64 << (bc & 63);
                        adj[bc * words + (ba >> 6)] |= 1u64 << (ba & 63);
                    }
                }
            } else {
                let mut row_bits = vec![0u64; words];
                for &ba in &row_blks {
                    row_bits[ba >> 6] |= 1u64 << (ba & 63);
                }
                for &ba in &row_blks {
                    for w in 0..words {
                        adj[ba * words + w] |= row_bits[w];
                    }
                    adj[ba * words + (ba >> 6)] &= !(1u64 << (ba & 63));
                }
            }
        }
    }
    let (flops_nat, fill_blks) = elim_flops(&adj, words, &bsz, None);
    if fill_blks == 0 || flops_nat < MINFLOP {
        return None;
    }
    // The model's own order for its flexes, when it still serves.
    let seeded = seed_perm(m, &global, &bstart, &bsz)
        .filter(|_| !dynamic)
        .map(|p| {
            let flops = elim_flops(&adj, words, &bsz, Some(&p)).0;
            (p, flops)
        })
        .filter(|x| 5 * x.1 < 4 * flops_nat);
    let (bperm, flops_perm) = match seeded {
        Some(x) => x,
        None => super::sparse::min_degree(&mut adj, nb, &bsz, flops_nat)?,
    };
    let mut order = vec![0usize; nb];
    for b in 0..nb {
        order[bperm[b]] = b;
    }
    let mut perm = vec![0usize; nv];
    let mut cursor = 0;
    for &b in &order {
        for a in 0..bsz[b] {
            perm[bstart[b] + a] = cursor;
            cursor += 1;
        }
    }
    // A fifth fewer flops at least, and enough to pay for the permuting.
    let nm: usize = d.m_rows.iter().map(|r| r.len() + 1).sum();
    let nj: usize = d.efc_cols.iter().map(Vec::len).sum();
    let ns: usize = c.s.iter().map(Vec::len).sum();
    let saved = flops_nat - flops_perm;
    if saved < MINSAVE || saved <= 16 * (nj + nm + ns) as i64 {
        return None;
    }
    Some(perm)
}

/// What eliminating the blocks costs, along their elimination tree in the
/// natural order or `perm`'s (`primalBlockElimFlops`), and the blocks it
/// fills in.
fn elim_flops(adj: &[u64], words: usize, bsz: &[usize], perm: Option<&[usize]>) -> (i64, usize) {
    let nb = bsz.len();
    let mut order: Vec<usize> = (0..nb).collect();
    if let Some(p) = perm {
        for b in 0..nb {
            order[p[b]] = b;
        }
    }
    let mut parent = vec![usize::MAX; nb];
    let mut flag: Vec<usize> = (0..nb).collect();
    let mut wsum = vec![0usize; nb];
    let mut fill_blks = 0usize;
    for q in (0..nb).rev() {
        let bq = order[q];
        let sq = bsz[bq];
        for w in 0..words {
            let mut bits = adj[bq * words + w];
            while bits != 0 {
                let bu = (w << 6) + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let mut p = perm.map_or(bu, |x| x[bu]);
                if p <= q {
                    continue;
                }
                let mut hop = 0;
                while flag[p] != q {
                    flag[p] = q;
                    wsum[p] += sq;
                    fill_blks += hop;
                    hop = 1;
                    if parent[p] == usize::MAX {
                        parent[p] = q;
                        break;
                    }
                    p = parent[p];
                }
            }
        }
    }
    let mut flops: i64 = 0;
    for p in 0..nb {
        for a in 1..=bsz[order[p]] {
            let lnnz = (wsum[p] + a) as i64;
            flops += lnnz * lnnz;
        }
    }
    (flops, fill_blks)
}

/// The blocks in the order the model keeps for its flexes' points
/// (`primalSeedModelPerm`), the others first.
fn seed_perm(m: &Model, global: &[usize], bstart: &[usize], bsz: &[usize]) -> Option<Vec<usize>> {
    let order = &m.efm.as_ref()?.perm;
    let nb = bstart.len();
    let mut perm = vec![usize::MAX; nb];
    let mut seeded = 0;
    for i in order {
        let Ok(l) = global.binary_search(i) else {
            continue;
        };
        let Ok(b) = bstart.binary_search(&l) else {
            continue;
        };
        if bsz[b] == 3 && perm[b] == usize::MAX {
            perm[b] = seeded;
            seeded += 1;
        }
    }
    if seeded < 4 {
        return None;
    }
    let mut first = 0;
    for p in &mut perm {
        if *p == usize::MAX {
            *p = first;
            first += 1;
        } else {
            *p += nb - seeded;
        }
    }
    Some(perm)
}

/// Factor the Hessian (`FactorizeHessian`), rebuilding it first when
/// asked, then take in the cones.
fn factorize_hessian(m: &Model, d: &Data, c: &mut Ctx, recompute: bool) {
    if recompute {
        make_hessian(m, d, c);
        c.hdirty = false;
        c.ndowndate = 0;
    }
    // The factor waits when the cones are to be folded into H first.
    c.cone_fold = None;
    c.lvalid = false;
    if !cone_fold(d, c, 0) {
        factor_h(c);
        c.lvalid = true;
    }
    if c.ncone > 0 {
        hessian_cone(m, d, c);
    }
}

/// An elliptic cone's Hessian as `VᵀV`, `V` of `dim` columns and at most
/// `dim − 1` rows (`primalConeFactor`); its rows' number.
fn cone_factor(con: &constraint::Contact, d0: f64, jar: &[f64]) -> ([f64; 30], usize) {
    let mut v = [0.0; 30];
    let (dim, mu, friction) = (con.dim, con.mu, &con.friction);
    let k = dim - 1;
    // The ray's coordinates: `N`, and `u` along the tangents.
    let n = jar[0] * mu;
    let mut u = [0.0; 5];
    for j in 0..k {
        u[j] = jar[j + 1] * friction[j];
    }
    let t = mj_norm(&u[..k]);
    let dm = d0 / (mu * mu * (1.0 + mu * mu));
    if t <= 0.0 || dm <= 0.0 {
        return (v, 0);
    }
    let sqrt_dm = dm.sqrt();
    for x in &mut u[..k] {
        *x /= t;
    }
    // √Dm·μ·(1, −u∘friction).
    let w0 = sqrt_dm * mu;
    v[0] = w0;
    for j in 0..k {
        v[j + 1] = -w0 * u[j] * friction[j];
    }
    // The tangential curvature, across `u`.
    let s = mu * mu - mu * (n / t);
    if s <= 0.0 {
        return (v, 1);
    }
    let wt = sqrt_dm * s.sqrt();
    if k == 2 {
        v[4] = -wt * u[1] * friction[0];
        v[5] = wt * u[0] * friction[1];
        return (v, 2);
    }
    // Rows of the Householder reflector `I − 2uuᵀ/uᵀu`.
    u[0] += if u[0] >= 0.0 { 1.0 } else { -1.0 };
    let inv_uu = 2.0 / mj_dot(&u, &u, k);
    for r in 1..k {
        let scale = inv_uu * u[r];
        for j in 0..k {
            let id = if j == r { 1.0 } else { 0.0 };
            v[r * dim + j + 1] = wt * (id - scale * u[j]) * friction[j];
        }
    }
    (v, k)
}

/// `V·J` over the dofs `src` of a contact's rows from `i` on
/// (`primalConeMulJ`; a contact's `V`'s first column is zero after its first
/// row, a capstan block's is `full`).
fn cone_mul_j(
    d: &Data,
    nv: usize,
    i: usize,
    (v, nrow, dim): (&[f64], usize, usize),
    full: bool,
    src: &[usize],
) -> Vec<f64> {
    let mut out = Vec::with_capacity(nrow * src.len());
    for r in 0..nrow {
        let c0 = usize::from(r > 0 && !full);
        for &k in src {
            let mut s = v[r * dim + c0] * d.efc_j[(i + c0) * nv + k];
            for c in c0 + 1..dim {
                s += v[r * dim + c] * d.efc_j[(i + c) * nv + k];
            }
            out.push(s);
        }
    }
    out
}

/// What a rank-one update of the factor by row `i` — dense, by any of
/// `nrows` rows — costs (`primalRowUpdateCost`).
fn row_update_cost(d: &Data, c: &Ctx, i: usize, nrows: usize) -> usize {
    if let Some(f) = &c.sp {
        return c.pcols[i].last().map_or(0, |&k| f.pathcost[k]);
    }
    let nv = c.nv;
    (0..nv)
        .find(|&k| (0..nrows).any(|r| d.efc_j[(i + r) * nv + k] != 0.0))
        .map_or(0, |k| (nv - k) * (nv - k + 1) / 2)
}

/// Whether folding the cones into H and factoring once is cheaper than
/// rank-one updates for each (`HessianConeFold`), as last decided.
fn cone_fold(d: &Data, c: &mut Ctx, cost_l: usize) -> bool {
    if c.ncone == 0 {
        return false;
    }
    if let Some(fold) = c.cone_fold {
        return fold;
    }
    let (mut u, mut s) = (0, 0);
    let mut i = 0;
    while i < c.nefc {
        if d.efc_state[i] != EfcState::Cone {
            i += 1;
            continue;
        }
        let (dim, nupd) = if d.efc_type[i] == EfcType::FrictionCapstan {
            let m = super::capstan::block(d, i).m;
            (m, m)
        } else {
            let dim = d.contacts[d.efc_id[i]].dim;
            (dim, dim - 1)
        };
        if c.sp.is_some() {
            let nnz = c.pcols[i].len();
            u += nupd * row_update_cost(d, c, i, 1);
            s += nupd * nnz * nnz;
        } else {
            u += nupd * row_update_cost(d, c, i, dim);
        }
        i += dim;
    }
    let fold = if c.sp.is_some() {
        cost_l + 10 * u > c.lflops + 2 * s
    } else {
        10 * u > c.lflops
    };
    c.cone_fold = Some(fold);
    fold
}

/// The factor with the cones' Hessians (`HessianCone`): of H with them
/// added, or H's own updated by each of their factors' rows.
fn hessian_cone(m: &Model, d: &Data, c: &mut Ctx) {
    let (nv, n) = (c.nv, c.nefc);
    let fold = cone_fold(d, c, 0);
    let mut target = match (&c.sp, fold) {
        (Some(_), true) => c.l.clone(),
        (Some(f), false) => f.l.clone(),
        (None, true) => c.h.clone().expect("cones keep H"),
        (None, false) => c.l.clone(),
    };
    let mut i = 0;
    while i < n {
        if d.efc_state[i] != EfcState::Cone {
            i += 1;
            continue;
        }
        let full = d.efc_type[i] == EfcType::FrictionCapstan;
        let (v, nrow, dim) = if full {
            let b = super::capstan::block(d, i);
            let (v, nrow) = b.factor(&c.jaref[i..], &d.efc_r[i..]);
            (v.to_vec(), nrow, b.m)
        } else {
            let con = &d.contacts[d.efc_id[i]];
            let (v, nrow) = cone_factor(con, d.efc_d[i], &c.jaref[i..i + con.dim]);
            (v.to_vec(), nrow, con.dim)
        };
        if let Some(f) = &c.sp {
            // Over the contact's columns, the same in all its rows.
            let cols = &c.pcols[i];
            let nnz = cols.len();
            if nrow > 0 && nnz > 0 {
                let ltj = cone_mul_j(d, nv, i, (&v, nrow, dim), full, &c.psrc[i]);
                if fold {
                    add_cone_outer(&mut target, nv, cols, &ltj, nrow);
                } else {
                    for r in 0..nrow {
                        f.update(&mut target, &ltj[r * nnz..(r + 1) * nnz], cols, true);
                    }
                }
            }
        } else if nrow > 0 {
            if fold {
                let cols: Vec<usize> = (0..nv)
                    .filter(|&k| (0..dim).any(|r| d.efc_j[(i + r) * nv + k] != 0.0))
                    .collect();
                let ltj = cone_mul_j(d, nv, i, (&v, nrow, dim), full, &cols);
                add_cone_outer(&mut target, nv, &cols, &ltj, nrow);
            } else {
                let all: Vec<usize> = (0..nv).collect();
                let mut ltj = cone_mul_j(d, nv, i, (&v, nrow, dim), full, &all);
                for x in ltj.chunks_mut(nv) {
                    chol_update(&mut target, x, nv, true);
                }
            }
        }
        i += dim;
    }
    if !fold {
        c.lcone = target;
        return;
    }
    let rank = if let Some(f) = &mut c.sp {
        let h = sparse_rows(&c.hrows, &target, nv);
        let own = f.l.clone();
        let rank = f.numeric(&h, MINVAL);
        c.lcone = std::mem::replace(&mut f.l, own);
        rank
    } else {
        let rank = chol_factor(&mut target, nv, MINVAL);
        c.lcone = target;
        rank
    };
    if rank < nv && c.hdirty {
        factorize_hessian(m, d, c, true);
    }
}

/// `H += LᵀL`, `L` of `nrow` rows over the columns `cols`
/// (`primalAddConeOuterSparse`, `primalAddConeOuterDense`).
fn add_cone_outer(h: &mut [f64], nv: usize, cols: &[usize], ltj: &[f64], nrow: usize) {
    let nnz = cols.len();
    for a in 0..nnz {
        for b in 0..=a {
            let mut s = ltj[a] * ltj[b];
            for r in 1..nrow {
                s += ltj[r * nnz + a] * ltj[r * nnz + b];
            }
            h[cols[a] * nv + cols[b]] += s;
        }
    }
}

/// `PRIMAL_MAX_DOWNDATE`: the downdates H may accumulate before it is
/// rebuilt.
const MAX_DOWNDATE: usize = 32;

/// Follow the rows that entered or left the quadratic state
/// (`HessianIncremental`): H itself where it is kept, and its factor a row
/// at a time, or anew from H when that is cheaper or the cones are to be
/// folded in; H is rebuilt once too many rows have been taken out of it,
/// or accuracy is lost.
fn hessian_incremental(m: &Model, d: &Data, c: &mut Ctx, oldstate: &[EfcState]) {
    let (nv, n) = (c.nv, c.nefc);
    let sparse = c.sp.is_some();
    let keeps_h = sparse || c.h.is_some();
    let quad = |s: EfcState| s == EfcState::Quadratic;
    let mut u_quad = 0;
    let mut ndowndate_step = 0;
    for i in 0..n {
        if oldstate[i] == d.efc_state[i] {
            continue;
        }
        c.cone_fold = None;
        if keeps_h && quad(oldstate[i]) != quad(d.efc_state[i]) {
            ndowndate_step += usize::from(quad(oldstate[i]));
            u_quad += row_update_cost(d, c, i, 1);
        }
    }
    if ndowndate_step > 0 && c.ndowndate + ndowndate_step >= MAX_DOWNDATE {
        factorize_hessian(m, d, c, true);
        return;
    }
    let refactor = keeps_h && (!c.lvalid || 10 * u_quad > c.lflops);
    let cost_l = if refactor { c.lflops } else { 10 * u_quad };
    let use_fold = cone_fold(d, c, cost_l);
    if refactor || use_fold {
        c.lvalid = false;
    }
    for i in 0..n {
        let is = quad(d.efc_state[i]);
        if quad(oldstate[i]) == is {
            continue;
        }
        if keeps_h {
            // H ± D·JᵀJ (`primalAddRowOuterSparse`, `primalAddRowOuterDense`).
            let scl = if is { d.efc_d[i] } else { -d.efc_d[i] };
            let row = &d.efc_j[i * nv..(i + 1) * nv];
            if sparse {
                let (cols, src) = (&c.pcols[i], &c.psrc[i]);
                for (a, &r) in cols.iter().enumerate() {
                    let va = scl * row[src[a]];
                    if va == 0.0 {
                        continue;
                    }
                    for b in 0..=a {
                        c.l[r * nv + cols[b]] += va * row[src[b]];
                    }
                }
            } else if let Some(h) = &mut c.h {
                for r in (0..nv).filter(|&r| row[r] != 0.0) {
                    let s = scl * row[r];
                    for k in 0..=r {
                        h[r * nv + k] += row[k] * s;
                    }
                }
            }
            if !is {
                c.hdirty = true;
                c.ndowndate += 1;
            }
            if !c.lvalid {
                continue;
            }
        }
        let sq = d.efc_d[i].sqrt();
        let rank = if let Some(f) = &mut c.sp {
            let x: Vec<f64> = c.psrc[i]
                .iter()
                .map(|&k| d.efc_j[i * nv + k] * sq)
                .collect();
            let mut l = std::mem::take(&mut f.l);
            let rank = f.update(&mut l, &x, &c.pcols[i], is);
            f.l = l;
            rank
        } else {
            let mut x: Vec<f64> = d.efc_j[i * nv..(i + 1) * nv]
                .iter()
                .map(|v| v * sq)
                .collect();
            chol_update(&mut c.l, &mut x, nv, is)
        };
        if rank < nv {
            factorize_hessian(m, d, c, true);
            return;
        }
    }
    if !use_fold && !c.lvalid {
        let rank = factor_h(c);
        c.lvalid = true;
        if rank < nv && c.hdirty {
            factorize_hessian(m, d, c, true);
            return;
        }
    }
    if c.ncone > 0 {
        hessian_cone(m, d, c);
    }
}

/// The lower triangle `h` as rows of the sparse pattern.
fn sparse_rows(hrows: &[Vec<usize>], h: &[f64], nv: usize) -> Vec<Vec<(usize, f64)>> {
    hrows
        .iter()
        .enumerate()
        .map(|(r, cols)| cols.iter().map(|&k| (k, h[r * nv + k])).collect())
        .collect()
}

/// The factor from H as it stands (`primalFactorH`); the rank.
fn factor_h(c: &mut Ctx) -> usize {
    let nv = c.nv;
    if let Some(f) = &mut c.sp {
        return f.numeric(&sparse_rows(&c.hrows, &c.l, nv), MINVAL);
    }
    if let Some(h) = &c.h {
        c.l = h.clone();
    }
    chol_factor(&mut c.l, nv, MINVAL)
}

/// Four lanes of MuJoCo's `mjtNum4`; a horizontal sum is
/// `(l0 + l2) + (l1 + l3)` (`v4_sum`).
type V4 = [f64; 4];

fn v4_sum(a: V4) -> f64 {
    (a[0] + a[2]) + (a[1] + a[3])
}

/// Four contiguous elliptic contacts of one dimension, a lane each
/// (the `CONE4_*` layout): the bottom zone's quadratic, the cone's
/// coordinates at `alpha = 0`, and the friction coefficients.
#[derive(Clone, Copy, Default)]
struct Cone4 {
    q0: V4,
    q1: V4,
    q2: V4,
    u0: V4,
    t0: V4,
    dm: V4,
    mu: V4,
    f: [V4; 5],
}

/// A run of rows from the first elliptic contact on (`mjConeRun`):
/// `dim` 3, 4 or 6 for batches of four such contacts, 0 for rows taken
/// one at a time.
#[derive(Clone, Copy)]
struct ConeRun {
    start: usize,
    end: usize,
    dim: usize,
}

/// The dimension if four contiguous elliptic contacts of one dimension
/// (3, 4 or 6) start at `pos`, else 0 (`matchConeBatch4`).
fn match_cone_batch4(d: &Data, nefc: usize, pos: usize) -> usize {
    if d.efc_type[pos] != EfcType::ContactElliptic {
        return 0;
    }
    let dim = d.contacts[d.efc_id[pos]].dim;
    if (dim != 3 && dim != 4 && dim != 6) || pos + 4 * dim > nefc {
        return 0;
    }
    for k in 1..4 {
        let p = pos + k * dim;
        if d.efc_type[p] != EfcType::ContactElliptic || d.contacts[d.efc_id[p]].dim != dim {
            return 0;
        }
    }
    dim
}

/// The first elliptic contact row and the runs after it
/// (`PrimalPointers`' scan, `scanConeRuns`).
fn scan_cone_runs(d: &Data, c: &mut Ctx) {
    const MAXCONERUNS: usize = 64;
    let nefc = c.nefc;
    c.cone_start = nefc;
    c.cone_runs.clear();
    if let Some(i) = (c.ne + c.nf..nefc).find(|&i| d.efc_type[i] == EfcType::ContactElliptic) {
        c.cone_start = i;
    } else {
        return;
    }
    let mut pos = c.cone_start;
    while pos < nefc {
        // The last slot takes whatever is left, row by row.
        if c.cone_runs.len() == MAXCONERUNS - 1 {
            c.cone_runs.push(ConeRun {
                start: pos,
                end: nefc,
                dim: 0,
            });
            break;
        }
        let dim = match_cone_batch4(d, nefc, pos);
        let start = pos;
        if dim != 0 {
            loop {
                pos += 4 * dim;
                if !(pos < nefc && match_cone_batch4(d, nefc, pos) == dim) {
                    break;
                }
            }
            c.cone_runs.push(ConeRun {
                start,
                end: pos,
                dim,
            });
        } else {
            loop {
                pos += if d.efc_type[pos] == EfcType::ContactElliptic {
                    d.contacts[d.efc_id[pos]].dim
                } else {
                    1
                };
                if !(pos < nefc && match_cone_batch4(d, nefc, pos) == 0) {
                    break;
                }
            }
            c.cone_runs.push(ConeRun {
                start,
                end: pos,
                dim: 0,
            });
        }
    }
}

/// Row `j` of four contiguous `dim`-row contacts from `i`, a lane
/// each.
fn lanes(x: &[f64], i: usize, dim: usize, j: usize) -> V4 {
    [
        x[i + j],
        x[i + dim + j],
        x[i + 2 * dim + j],
        x[i + 3 * dim + j],
    ]
}

/// The line search's quadratics and cone quantities (`PrimalPrepare`):
/// the Gauss term with the equality rows folded in, and per elliptic
/// contact the bottom zone's quadratic and the cone at `alpha = 0`.
/// Unilateral rows are evaluated straight from `Jaref`, `Jv`, `D`.
fn prepare(d: &Data, c: &mut Ctx) {
    let nv = c.nv;
    let mut qg1 = mj_dot(&c.search, &c.ma, nv) - mj_dot(&c.qfrc_smooth, &c.search, nv);
    let mut qg2 = mj_dot(&c.search, &c.mv, nv) / 2.0;
    if c.ne > 0 {
        let (mut eq1, mut eq2) = ([0.0; 4], [0.0; 4]);
        let mut i = 0;
        while i + 4 <= c.ne {
            for l in 0..4 {
                let (j0, jv, dd) = (c.jaref[i + l], c.jv[i + l], d.efc_d[i + l]);
                eq1[l] += jv * (dd * j0);
                eq2[l] += 0.5 * ((jv * dd) * jv);
            }
            i += 4;
        }
        qg1 += v4_sum(eq1);
        qg2 += v4_sum(eq2);
        while i < c.ne {
            let (jv, dd) = (c.jv[i], d.efc_d[i]);
            qg1 += jv * (dd * c.jaref[i]);
            qg2 += (jv * dd * jv) / 2.0;
            i += 1;
        }
    }
    // Capstan blocks at alpha 0 (`PrimalPrepareCapstan`): the active set in
    // the first row, each one's force and the face's Hessian times `Jv`.
    let mut i = c.ne;
    while i < c.ne + c.nf {
        if d.efc_type[i] != EfcType::FrictionCapstan {
            i += 1;
            continue;
        }
        let b = super::capstan::block(d, i);
        let (f0, hv, sig) = b.force_dir(&c.jaref[i..], &d.efc_r[i..], &c.jv[i..]);
        c.quad[i][0] = f64::from(sig);
        for k in 0..b.m {
            c.quad[i + k][1] = f0[k];
            c.quad[i + k][2] = hv[k];
        }
        i += b.m;
    }
    c.quad_gauss[1] = qg1;
    c.quad_gauss[2] = qg2;
    c.cone4.clear();
    for r in 0..c.cone_runs.len() {
        let run = c.cone_runs[r];
        if run.dim != 0 {
            // Batches of four contacts (`PrimalPrepareElliptic3/4/6`).
            let dim = run.dim;
            let mut i = run.start;
            while i < run.end {
                let con: [&constraint::Contact; 4] =
                    std::array::from_fn(|l| &d.contacts[d.efc_id[i + l * dim]]);
                let mut w = Cone4::default();
                for l in 0..4 {
                    w.mu[l] = con[l].mu;
                }
                let j0 = lanes(&c.jaref, i, dim, 0);
                let k0 = lanes(&c.jv, i, dim, 0);
                let d0 = lanes(&d.efc_d, i, dim, 0);
                let (mut q0, mut q1, mut q2, mut uu) = ([0.0; 4], [0.0; 4], [0.0; 4], [0.0; 4]);
                for l in 0..4 {
                    let dj0 = d0[l] * j0[l];
                    q0[l] = j0[l] * dj0;
                    q1[l] = k0[l] * dj0;
                    q2[l] = (k0[l] * d0[l]) * k0[l];
                }
                for j in 1..dim {
                    let jj = lanes(&c.jaref, i, dim, j);
                    let kj = lanes(&c.jv, i, dim, j);
                    let dj = lanes(&d.efc_d, i, dim, j);
                    for l in 0..4 {
                        let fj = con[l].friction[j - 1];
                        w.f[j - 1][l] = fj;
                        let djj = dj[l] * jj[l];
                        q0[l] += jj[l] * djj;
                        q1[l] += kj[l] * djj;
                        q2[l] += (kj[l] * dj[l]) * kj[l];
                        let uj = jj[l] * fj;
                        uu[l] += uj * uj;
                    }
                }
                for l in 0..4 {
                    let mu2 = w.mu[l] * w.mu[l];
                    w.q0[l] = 0.5 * q0[l];
                    w.q1[l] = q1[l];
                    w.q2[l] = 0.5 * q2[l];
                    w.u0[l] = j0[l] * w.mu[l];
                    w.t0[l] = uu[l].sqrt();
                    w.dm[l] = d0[l] / (mu2 * (1.0 + mu2));
                }
                c.cone4.push(w);
                i += 4 * dim;
            }
            continue;
        }
        // One contact at a time (`PrimalPrepareEllipticScalar`).
        let mut i = run.start;
        while i < run.end {
            if d.efc_type[i] != EfcType::ContactElliptic {
                i += 1;
                continue;
            }
            let dd = d.efc_d[i];
            let dj0 = dd * c.jaref[i];
            let mut q = [0.0; 9];
            q[0] = c.jaref[i] * dj0;
            q[1] = c.jv[i] * dj0;
            q[2] = c.jv[i] * dd * c.jv[i];
            let con = &d.contacts[d.efc_id[i]];
            let (dim, mu, fr) = (con.dim, con.mu, con.friction);
            let mut uu = 0.0;
            for j in 1..dim {
                let djj = d.efc_d[i + j] * c.jaref[i + j];
                q[0] += c.jaref[i + j] * djj;
                q[1] += c.jv[i + j] * djj;
                q[2] += c.jv[i + j] * d.efc_d[i + j] * c.jv[i + j];
                let u = c.jaref[i + j] * fr[j - 1];
                uu += u * u;
            }
            q[3] = c.jaref[i] * mu;
            q[4] = c.jv[i] * mu;
            q[5] = uu.sqrt();
            q[6] = dd / ((mu * mu) * (1.0 + (mu * mu)));
            q[0] /= 2.0;
            q[2] /= 2.0;
            c.quad[i] = q;
            i += dim;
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

/// Where a cone's ray coordinates `(n, t)` lie: top 1, bottom 2,
/// middle 3 (`ellipticZone`).
fn elliptic_zone(n: f64, t: f64, mu: f64) -> u8 {
    if t <= 0.0 {
        return if n < 0.0 { 2 } else { 1 };
    }
    if n >= mu * t {
        1
    } else if mu * n + t <= 0.0 {
        2
    } else {
        3
    }
}

/// A capstan block's `cost(alpha) − cost(0)` from its forces at both ends
/// (`capstanCostDif`).
fn capstan_cost_dif(
    d: &Data,
    c: &Ctx,
    i: usize,
    m: usize,
    alpha: f64,
    f_a: &[f64],
    sig: i32,
) -> f64 {
    let v = &c.jv[i..];
    if sig >= 0 && c.quad[i][0] == f64::from(sig) {
        let (mut slope, mut curv) = (0.0, 0.0);
        for k in 0..m {
            slope -= v[k] * c.quad[i + k][1];
            curv += v[k] * c.quad[i + k][2];
        }
        return alpha * (slope + alpha * curv / 2.0);
    }
    let mut dif = 0.0;
    for k in 0..m {
        let (f0, r) = (c.quad[i + k][1], d.efc_r[i + k]);
        let del = f_a[k] - f0;
        dif -= alpha * v[k] * f_a[k] + del * (c.jaref[i + k] + r * f0) + r * del * del / 2.0;
    }
    dif
}

/// An elliptic cone's `cost(alpha) − cost(0)` (`ellipticCostDif`).
fn elliptic_cost_dif(q: &[f64; 9], alpha: f64, mu: f64, n: f64, t: f64, tsqr_delta: f64) -> f64 {
    let (u0, v0, t0, dm) = (q[3], q[4], q[5], q[6]);
    match (elliptic_zone(u0, t0, mu), elliptic_zone(n, t, mu)) {
        (1, 1) => 0.0,
        (2, 2) => alpha * alpha * q[2] + alpha * q[1],
        // Rationalized, against cancellation.
        (3, 3) => {
            let t_delta = tsqr_delta / (t + t0);
            let r_delta = alpha * v0 - mu * t_delta;
            let r0 = u0 - mu * t0;
            dm * r_delta * (2.0 * r0 + r_delta) / 2.0
        }
        (3, 2) => {
            let dq = alpha * (alpha * q[2] + q[1]);
            let boundary0 = mu * u0 + t0;
            dq + dm * boundary0 * boundary0 / 2.0
        }
        (2, 3) => {
            let dq = alpha * (alpha * q[2] + q[1]);
            let boundary = mu * n + t;
            dq - dm * boundary * boundary / 2.0
        }
        (1, 2) => alpha * alpha * q[2] + alpha * q[1] + q[0],
        (1, 3) => {
            let r = n - mu * t;
            dm * r * r / 2.0
        }
        (3, 1) => {
            let r0 = u0 - mu * t0;
            -dm * r0 * r0 / 2.0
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

/// A batch of four `dim`-row elliptic contacts from row `i`: each
/// lane's cost difference and derivatives (`PrimalEvalElliptic3`,
/// `evalEllipticDim4`). `exact` (dimensions 4 and 6) associates the
/// products as the one-contact formulas do; dimension 3 does not.
fn eval_cone4(c: &Ctx, w: &Cone4, i: usize, dim: usize, alpha: f64, exact: bool) -> [V4; 3] {
    let nd = dim - 1;
    let k0 = lanes(&c.jv, i, dim, 0);
    let (mut u, mut v, mut wv) = ([[0.0; 4]; 5], [[0.0; 4]; 5], [[0.0; 4]; 5]);
    let mut tsqr = [0.0; 4];
    for j in 0..nd {
        let jj = lanes(&c.jaref, i, dim, j + 1);
        let kj = lanes(&c.jv, i, dim, j + 1);
        for l in 0..4 {
            u[j][l] = jj[l] * w.f[j][l];
            v[j][l] = kj[l] * w.f[j][l];
            wv[j][l] = u[j][l] + alpha * v[j][l];
            tsqr[l] += wv[j][l] * wv[j][l];
        }
    }
    // 0.5·Dm·x², associated as the scalar code or as dimension 3.
    let half_dm_sq = |dm: f64, x: f64| {
        if exact {
            ((0.5 * dm) * x) * x
        } else {
            0.5 * (dm * (x * x))
        }
    };
    let (mut vc, mut vd0, mut vd1) = ([0.0; 4], [0.0; 4], [0.0; 4]);
    for l in 0..4 {
        let (mu, dm, u0, t0) = (w.mu[l], w.dm[l], w.u0[l], w.t0[l]);
        let v0 = k0[l] * mu;
        let n = u0 + alpha * v0;
        let t = tsqr[l].sqrt();
        // Zones at 0 and at alpha (`ellipticZones4`).
        let top0 = u0 >= mu * t0;
        let bot0 = !top0 && (t0 <= 0.0 || mu * u0 + t0 <= 0.0);
        let mid0 = !(top0 || bot0);
        let top = n >= mu * t;
        let bot = !top && (tsqr[l] <= 0.0 || mu * n + t <= 0.0);
        let mid = !(top || bot);
        // The bottom zone and the crossings (`ellipticBaseAndCross4`).
        let (q0, q1, q2) = (w.q0[l], w.q1[l], w.q2[l]);
        let dq = alpha * (alpha * q2 + q1);
        let dqbb = if exact {
            (alpha * alpha) * q2 + alpha * q1
        } else {
            dq
        };
        let mut cc = if bot0 && bot { dqbb } else { 0.0 };
        let q22 = q2 + q2;
        let mut d0 = if bot {
            if exact {
                ((2.0 * alpha) * q2) + q1
            } else {
                alpha * q22 + q1
            }
        } else {
            0.0
        };
        let mut d1 = if bot { q22 } else { 0.0 };
        if (top0 != top) || (bot0 != bot) {
            let gap0 = half_dm_sq(dm, mu * u0 + t0);
            let gap = half_dm_sq(dm, mu * n + t);
            let cm0 = half_dm_sq(dm, u0 - mu * t0);
            let cm = half_dm_sq(dm, n - mu * t);
            cc += if mid0 && bot { dq + gap0 } else { 0.0 };
            cc += if bot0 && mid { dq - gap } else { 0.0 };
            cc += if top0 && bot { dqbb + q0 } else { 0.0 };
            cc += if top0 && mid { cm } else { 0.0 };
            cc -= if mid0 && top { cm0 } else { 0.0 };
            cc -= if bot0 && top { q0 } else { 0.0 };
        }
        // Middle to middle (`ellipticMidCost4`).
        if mid0 && mid {
            let mut tsqr_delta = 0.0;
            for j in 0..nd {
                tsqr_delta += (alpha * v[j][l]) * (u[j][l] + wv[j][l]);
            }
            let t_delta = tsqr_delta / (t + t0);
            let r_delta = alpha * v0 - mu * t_delta;
            let r0 = u0 - mu * t0;
            let r2 = (r0 + r0) + r_delta;
            cc += if exact {
                ((0.5 * dm) * r_delta) * r2
            } else {
                0.5 * (dm * (r_delta * r2))
            };
        }
        // The middle zone's derivatives (`ellipticMidDeriv4`).
        if mid {
            let mut wvs = 0.0;
            for j in 0..nd {
                wvs += wv[j][l] * v[j][l];
            }
            let (t1, nt, det);
            if exact {
                let mut what = [0.0; 5];
                for j in 0..nd {
                    what[j] = wv[j][l] / t;
                }
                let mut dt = 0.0;
                for j in 0..nd {
                    for k in j + 1..nd {
                        let x = what[j] * v[k][l] - what[k] * v[j][l];
                        dt += x * x;
                    }
                }
                det = dt;
                t1 = wvs / t;
                nt = n / t;
            } else {
                let tinv = 1.0 / t;
                let x = (wv[0][l] * tinv) * v[1][l] - (wv[1][l] * tinv) * v[0][l];
                det = x * x;
                t1 = wvs * tinv;
                nt = n * tinv;
            }
            let dnmt = v0 - mu * t1;
            let nmt = n - mu * t;
            d0 += if exact {
                (dm * nmt) * dnmt
            } else {
                dm * (nmt * dnmt)
            };
            d1 += dm * (dnmt * dnmt - (nt - mu) * (mu * det));
        }
        vc[l] = cc;
        vd0[l] = d0;
        vd1[l] = d1;
    }
    [vc, vd0, vd1]
}

/// The cost along the search direction, less its value at 0, and its
/// two derivatives (`PrimalEval`).
fn eval(d: &Data, c: &Ctx, alpha: f64, ls_iter: &mut usize) -> Pnt {
    *ls_iter += 1;
    let mut cost = 0.0;
    let mut der = [0.0; 2];
    let (mut qg1, mut qg2) = (c.quad_gauss[1], c.quad_gauss[2]);
    // Friction rows (`PrimalEvalFriction`; its lanes are summed in
    // sequence, so one row at a time is the same).
    for i in (c.ne..c.ne + c.nf).take_while(|&i| d.efc_type[i] != EfcType::FrictionCapstan) {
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
    }
    // Then the capstan blocks (`PrimalEvalCapstan`).
    let mut i = c.ne + c.nf
        - d.efc_type[c.ne..c.ne + c.nf]
            .iter()
            .filter(|t| **t == EfcType::FrictionCapstan)
            .count();
    while i < c.ne + c.nf {
        let b = super::capstan::block(d, i);
        let m = b.m;
        if b.taut() {
            let x: Vec<f64> = (i..i + m).map(|r| c.jaref[r] + alpha * c.jv[r]).collect();
            let (f, hv, sig) = b.force_dir(&x, &d.efc_r[i..], &c.jv[i..]);
            cost += capstan_cost_dif(d, c, i, m, alpha, &f, sig);
            der[0] -= mj_dot(&f, &c.jv[i..], m);
            der[1] += mj_dot(&hv, &c.jv[i..], m).max(0.0);
        }
        i += m;
    }
    // The unilateral rows before the first elliptic contact
    // (`PrimalEvalUnilateral`): four lanes at a time, the Gauss term's
    // slope spread over the lanes; then the rest in sequence.
    let u0 = c.ne + c.nf;
    let nuni = c.cone_start.saturating_sub(u0);
    let mut k = 0;
    if nuni >= 4 {
        let qg_d0 = (2.0 * alpha * qg2 + qg1) / 4.0;
        let (mut acc_c, mut acc_d0, mut acc_d1) = ([0.0; 4], [qg_d0; 4], [0.0; 4]);
        while k + 4 <= nuni {
            for l in 0..4 {
                let i = u0 + k + l;
                let (start, jv, dd) = (c.jaref[i], c.jv[i], d.efc_d[i]);
                let step = alpha * jv;
                let x = start + step;
                let (m_s, m_x) = (start < 0.0, x < 0.0);
                let djv = dd * jv;
                acc_d0[l] += if m_x { x * djv } else { 0.0 };
                acc_d1[l] += if m_x { jv * djv } else { 0.0 };
                // step·(start + x) staying active, x² entering, −start²
                // leaving.
                let va = if m_x {
                    if m_s {
                        step
                    } else {
                        x
                    }
                } else {
                    0.0 - start
                };
                let vb = if m_x {
                    if m_s {
                        start + x
                    } else {
                        x
                    }
                } else {
                    start
                };
                acc_c[l] += if m_s || m_x {
                    0.5 * (dd * (va * vb))
                } else {
                    0.0
                };
            }
            k += 4;
        }
        cost += v4_sum(acc_c) + alpha * (alpha * qg2 + qg1);
        der[0] += v4_sum(acc_d0);
        der[1] += v4_sum(acc_d1) + 2.0 * qg2;
        qg1 = 0.0;
        qg2 = 0.0;
    }
    while k < nuni {
        let i = u0 + k;
        let (start, jv, dd) = (c.jaref[i], c.jv[i], d.efc_d[i]);
        let step = alpha * jv;
        let x = start + step;
        if x < 0.0 {
            let djv = dd * jv;
            der[0] += x * djv;
            der[1] += jv * djv;
            cost += if start < 0.0 {
                dd * step * (start + x) / 2.0
            } else {
                dd * x * x / 2.0
            };
        } else if start < 0.0 {
            cost -= dd * start * start / 2.0;
        }
        k += 1;
    }
    // Elliptic cones, run by run.
    let mut w4 = 0;
    for run in &c.cone_runs {
        if run.dim == 3 {
            // Lane accumulators over the run, then their sums.
            let (mut ac, mut a0, mut a1) = ([0.0; 4], [0.0; 4], [0.0; 4]);
            let mut i = run.start;
            while i < run.end {
                let [vc, vd0, vd1] = eval_cone4(c, &c.cone4[w4], i, 3, alpha, false);
                for l in 0..4 {
                    ac[l] += vc[l];
                    a0[l] += vd0[l];
                    a1[l] += vd1[l];
                }
                w4 += 1;
                i += 12;
            }
            cost += v4_sum(ac);
            der[0] += v4_sum(a0);
            der[1] += v4_sum(a1);
        } else if run.dim != 0 {
            // Lanes added in sequence, as one contact at a time would.
            let mut i = run.start;
            while i < run.end {
                let [vc, vd0, vd1] = eval_cone4(c, &c.cone4[w4], i, run.dim, alpha, true);
                for l in 0..4 {
                    cost += vc[l];
                    der[0] += vd0[l];
                    der[1] += vd1[l];
                }
                w4 += 1;
                i += 4 * run.dim;
            }
        } else {
            // `PrimalEvalEllipticScalar`.
            let mut i = run.start;
            while i < run.end {
                if d.efc_type[i] != EfcType::ContactElliptic {
                    let (start, jv, dd) = (c.jaref[i], c.jv[i], d.efc_d[i]);
                    let step = alpha * jv;
                    let x = start + step;
                    if x < 0.0 {
                        let djv = dd * jv;
                        der[0] += x * djv;
                        der[1] += jv * djv;
                        cost += if start < 0.0 {
                            dd * step * (start + x) / 2.0
                        } else {
                            dd * x * x / 2.0
                        };
                    } else if start < 0.0 {
                        cost -= dd * start * start / 2.0;
                    }
                    i += 1;
                    continue;
                }
                let con = &d.contacts[d.efc_id[i]];
                let (dim, mu) = (con.dim, con.mu);
                let q = &c.quad[i];
                let (u0, v0, dm) = (q[3], q[4], q[6]);
                let n = u0 + alpha * v0;
                let (mut v, mut w) = ([0.0; 5], [0.0; 5]);
                let (mut tsqr, mut wv, mut tsqr_delta) = (0.0, 0.0, 0.0);
                for j in 0..dim - 1 {
                    let uj = c.jaref[i + j + 1] * con.friction[j];
                    let vj = c.jv[i + j + 1] * con.friction[j];
                    let wj = uj + alpha * vj;
                    v[j] = vj;
                    w[j] = wj;
                    tsqr += wj * wj;
                    wv += wj * vj;
                    tsqr_delta += alpha * vj * (uj + wj);
                }
                let t = tsqr.sqrt();
                cost += elliptic_cost_dif(q, alpha, mu, n, t, tsqr_delta);
                if tsqr <= 0.0 {
                    if n < 0.0 {
                        der[0] += 2.0 * alpha * q[2] + q[1];
                        der[1] += 2.0 * q[2];
                    }
                } else if n >= mu * t {
                } else if mu * n + t <= 0.0 {
                    der[0] += 2.0 * alpha * q[2] + q[1];
                    der[1] += 2.0 * q[2];
                } else {
                    let mut what = [0.0; 5];
                    for j in 0..dim - 1 {
                        what[j] = w[j] / t;
                    }
                    // ‖What ∧ V‖² by Lagrange's identity.
                    let mut det = 0.0;
                    for j in 0..dim - 1 {
                        for k in j + 1..dim - 1 {
                            let djk = what[j] * v[k] - what[k] * v[j];
                            det += djk * djk;
                        }
                    }
                    let n1 = v0;
                    let t1 = wv / t;
                    der[0] += dm * (n - mu * t) * (n1 - mu * t1);
                    der[1] += dm * ((n1 - mu * t1) * (n1 - mu * t1) + (n / t - mu) * (-mu * det));
                }
                i += dim;
            }
        }
    }
    // What is left of the Gauss and equality quadratic.
    cost += alpha * alpha * qg2 + alpha * qg1;
    der[0] += 2.0 * alpha * qg2 + qg1;
    der[1] += 2.0 * qg2;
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

/// The point of lower cost, ties going to the flatter slope
/// (`primalBetterPnt`).
fn better_pnt(a: Pnt, b: Pnt) -> Pnt {
    if a.cost < b.cost || (a.cost == b.cost && a.d0.abs() <= b.d0.abs()) {
        a
    } else {
        b
    }
}

/// A safeguarded, Illinois-damped secant point strictly inside the
/// bracket, or its midpoint (`primalSecantAlpha`).
fn secant_alpha(pl: &Pnt, pr: &Pnt, wl: f64, wr: f64, used_mid: &mut bool) -> f64 {
    let (lo, hi) = (pl.alpha, pr.alpha);
    let gl = wl * pl.d0;
    let gr = wr * pr.d0;
    let denom = gr - gl;
    if denom > MINVAL {
        let t = (-gl / denom).clamp(0.1, 0.9);
        let cand = lo + t * (hi - lo);
        if cand > lo && cand < hi {
            *used_mid = false;
            return cand;
        }
    }
    *used_mid = true;
    (lo + hi) / 2.0
}

/// The bracketed search, an evaluation per iteration: a Newton step
/// from an endpoint, else a secant step, else the midpoint
/// (`primalSearchBracket`). The step and the improvement.
fn search_bracket(
    d: &Data,
    c: &Ctx,
    p1: &Pnt,
    p2: &Pnt,
    gtol: f64,
    lsmax: usize,
    it: &mut usize,
) -> (f64, f64) {
    let best_or_none = |a: Pnt, b: Pnt| {
        let best = better_pnt(a, b);
        if best.cost < 0.0 {
            (best.alpha, -best.cost)
        } else {
            (0.0, 0.0)
        }
    };
    let opposite = (p1.d0 < 0.0 && p2.d0 > 0.0) || (p1.d0 > 0.0 && p2.d0 < 0.0);
    if !opposite {
        return best_or_none(*p1, *p2);
    }
    // `pl` left with a negative slope, `pr` right with a positive
    // one; `p2`'s Newton step has been tried.
    let (mut pl, mut pr, mut tried_l, mut tried_r) = if p1.alpha < p2.alpha {
        (*p1, *p2, false, true)
    } else {
        (*p2, *p1, true, false)
    };
    #[derive(PartialEq)]
    enum Tier {
        Newton,
        Secant,
        Midpoint,
    }
    let (mut weight_l, mut weight_r) = (1.0, 1.0);
    let mut tier = Tier::Newton;
    let mut newton_streak = 0;
    while *it < lsmax {
        let (lo, hi) = (pl.alpha, pr.alpha);
        let width = hi - lo;
        let mid = (lo + hi) / 2.0;
        // The bracket is down to the precision of the numbers.
        if width <= 0.0 || mid <= lo || mid >= hi {
            return best_or_none(pl, pr);
        }
        let mut alpha = mid;
        let mut used_mid = false;
        let mut used_newton = false;
        let mut newton_from_left = false;
        let mut prev_slope = 0.0;
        if tier == Tier::Newton {
            let (mut alpha_l, mut valid_l) = (0.0, false);
            if !tried_l {
                alpha_l = pl.alpha - pl.d0 / pl.d1;
                valid_l = alpha_l > lo && alpha_l < hi;
            }
            let (mut alpha_r, mut valid_r) = (0.0, false);
            if !tried_r {
                alpha_r = pr.alpha - pr.d0 / pr.d1;
                valid_r = alpha_r > lo && alpha_r < hi;
            }
            if valid_l && (!valid_r || -pl.d0 <= pr.d0) {
                alpha = alpha_l;
                tried_l = true;
                used_newton = true;
                newton_from_left = true;
                prev_slope = -pl.d0;
            } else if valid_r {
                alpha = alpha_r;
                tried_r = true;
                used_newton = true;
                newton_from_left = false;
                prev_slope = pr.d0;
            } else {
                tier = Tier::Secant;
            }
        }
        if tier == Tier::Secant {
            alpha = secant_alpha(&pl, &pr, weight_l, weight_r, &mut used_mid);
        } else if tier == Tier::Midpoint {
            alpha = mid;
            used_mid = true;
        }
        let pnew = eval(d, c, alpha, it);
        if pnew.d0.abs() < gtol || pnew.d0 == 0.0 {
            return if pnew.cost < 0.0 {
                (pnew.alpha, -pnew.cost)
            } else {
                (0.0, 0.0)
            };
        }
        // The slope stopped increasing: the precision floor.
        if pnew.d0 <= pl.d0 || pnew.d0 >= pr.d0 {
            if used_mid || alpha == mid {
                return if pnew.cost < 0.0 {
                    (pnew.alpha, -pnew.cost)
                } else {
                    (0.0, 0.0)
                };
            }
            tier = Tier::Midpoint;
            continue;
        }
        if pnew.d0 < 0.0 {
            pl = pnew;
            tried_l = false;
            weight_l = 1.0;
            if weight_r > MINVAL {
                weight_r /= 2.0;
            }
        } else {
            pr = pnew;
            tried_r = false;
            weight_r = 1.0;
            if weight_l > MINVAL {
                weight_l /= 2.0;
            }
        }
        let new_width = pr.alpha - pl.alpha;
        if used_mid || new_width <= width / 2.0 {
            tier = Tier::Newton;
            newton_streak = 0;
        } else if used_newton {
            newton_streak += 1;
            let flipped = if newton_from_left {
                pnew.d0 > 0.0
            } else {
                pnew.d0 < 0.0
            };
            let fast_drop = flipped || pnew.d0.abs() <= prev_slope / 2.0;
            if !fast_drop || newton_streak >= 3 {
                tier = Tier::Secant;
            }
        } else {
            tier = Tier::Midpoint;
        }
    }
    best_or_none(pl, pr)
}

/// MuJoCo's exact line search on the piecewise-quadratic cost
/// (`PrimalSearch`) to `tol`; the step and the improvement.
fn search(m: &Model, d: &Data, c: &mut Ctx, tol: f64) -> (f64, f64) {
    let nv = c.nv;
    let snorm = mj_norm(&c.search);
    c.snorm = snorm;
    if snorm < MINVAL {
        return (0.0, 0.0);
    }
    let gtol = tol * snorm / c.scale;
    c.mv = mul_m(d, &c.search);
    if c.metric {
        super::efm::mul_add(d, &mut c.mv, &c.search);
    }
    c.jv = constraint::mul_jac(d, nv, &c.search);
    prepare(d, c);
    let mut it = 0;
    let lsmax = m.opt.ls_iterations;
    let p0 = eval(d, c, 0.0, &mut it);
    // Always one Newton step.
    let mut p1 = eval(d, c, p0.alpha - p0.d0 / p0.d1, &mut it);
    if p1.d0.abs() < gtol && (p1.alpha == 0.0 || p1.cost < 0.0) {
        return (p1.alpha, -p1.cost);
    }
    let dir = if p1.d0 < 0.0 { 1.0 } else { -1.0 };
    // Whether the first step overshot, so that [p0, p1] brackets.
    let bracketed = (p0.d0 < 0.0 && p1.d0 > 0.0) || (p0.d0 > 0.0 && p1.d0 < 0.0);
    // One-sided Newton walk, `p2` trailing `p1`; after an overshoot at
    // most two steps, and only inside (0, p1.alpha).
    let mut p2 = p0;
    let mut nstep = 0;
    while p1.d0 * dir <= -gtol && it < lsmax {
        let next = p1.alpha - p1.d0 / p1.d1;
        if bracketed {
            let in_bracket = if p1.alpha > 0.0 {
                next > 0.0 && next < p1.alpha
            } else {
                next < 0.0 && next > p1.alpha
            };
            if !in_bracket || nstep >= 2 {
                break;
            }
        }
        p2 = p1;
        nstep += 1;
        p1 = eval(d, c, next, &mut it);
        if p1.d0.abs() < gtol && p1.cost < 0.0 {
            return (p1.alpha, -p1.cost);
        }
    }
    if bracketed && p1.d0 * dir < 0.0 {
        p2 = p0;
    }
    // Could not bracket.
    if !bracketed && p1.d0 * dir < 0.0 && it >= lsmax {
        return (p1.alpha, -p1.cost);
    }
    search_bracket(d, c, &p1, &p2, gtol, lsmax, &mut it)
}

/// What the solvers scale their termination criteria by (`inertiaScale`):
/// the inverse trace of the inertia matrix, over the problem's own dofs —
/// all of them, or an island's.
fn inertia_scale(d: &Data) -> f64 {
    let nv = d.qacc.len();
    let mut trace = 0.0;
    for i in 0..nv {
        trace += d.m[i * nv + i];
    }
    1.0 / trace.max(MINVAL)
}

/// MuJoCo's primal solver (`mj_solPrimal`): Newton or conjugate gradients.
fn primal(m: &Model, d: &mut Data, newton: bool, island: bool) {
    let nv = d.qacc.len();
    let scale = inertia_scale(d);
    let nefc = d.efc_pos.len();
    let elliptic = m.opt.cone == Cone::Elliptic;
    // An island without constraints (the trees of an elastic flex are one
    // island whatever touches them): the smooth acceleration is the answer.
    if island && nefc == 0 {
        d.qacc = d.qacc_smooth.clone();
        d.qfrc_constraint = vec![0.0; nv];
        d.solver_niter = 0;
        return;
    }
    let mut c = Ctx {
        nv,
        nefc,
        ne: d.ne,
        nf: d.nf,
        qacc: d.qacc.clone(),
        ma: mul_m(d, &d.qacc),
        metric: d.efm.is_some(),
        prec: Default::default(),
        s: Vec::new(),
        qfrc_smooth: if d.efm.is_some() {
            super::efm::smooth_force(d)
        } else {
            d.qfrc_smooth.clone()
        },
        jaref: Vec::new(),
        grad: vec![0.0; nv],
        mgrad: vec![0.0; nv],
        search: vec![0.0; nv],
        mv: vec![0.0; nv],
        jv: vec![0.0; nefc],
        quad: vec![[0.0; 9]; nefc],
        quad_gauss: [0.0; 3],
        cone_start: nefc,
        cone_runs: Vec::new(),
        cone4: Vec::new(),
        snorm: 0.0,
        scale,
        l: Vec::new(),
        lcone: Vec::new(),
        h: None,
        cone_fold: None,
        lflops: 0,
        ncone: 0,
        hrows: Vec::new(),
        sp: None,
        hdirty: false,
        ndowndate: 0,
        lvalid: false,
        perm: None,
        pcols: Vec::new(),
        psrc: Vec::new(),
    };
    super::efm::mul_add(d, &mut c.ma, &c.qacc);
    if elliptic {
        scan_cone_runs(d, &mut c);
    }
    let ja = constraint::mul_jac(d, nv, &c.qacc);
    c.jaref = (0..nefc).map(|i| ja[i] - d.efc_aref[i]).collect();
    update_constraint(d, &mut c);
    update_grad(d, &mut c);
    // The gap bounds the cost, not the forces: Newton's exits ask for the
    // gradient's criterion too.
    let full = m.opt.tolerance;
    if newton && d.efm.as_ref().is_some_and(|e| e.skip != Skip::None) {
        // (The backbone alone: the metric's own factor is not worth it.)
        c.mgrad.clone_from(&c.grad);
        super::efm::backbone(d, &mut c.mgrad);
    } else if !newton || gradient(&c) < full {
        c.prec = super::efm::Prec::new(m, d, newton);
        update_mgrad(d, &mut c, false);
    }
    let mut p = Pass {
        newton,
        ready: false,
        done: false,
        iter: 0,
        used_pred: false,
        oldstate: d.efc_state.clone(),
    };
    p.done = p.converged(&c, full);
    p.prepare(m, d, &mut c, full);
    // Proximal friction (`primalnoslip`): the friction rows' reference
    // moved by what their regularization gave way, and solved again, until
    // it holds still. Otherwise one pass at the full tolerance.
    let prox_maxiter = if m.opt.primalnoslip && m.opt.noslip_iterations > 0 && has_friction(d) {
        m.opt.noslip_iterations
    } else {
        0
    };
    let mut shift = vec![0.0; nefc];
    let mut new_shift = vec![0.0; nefc];
    let mut pending = false;
    let mut tol = if prox_maxiter > 0 {
        full.max(1e-3)
    } else {
        full
    };
    let mut outer = 0;
    loop {
        let steps = solve_pass(m, d, &mut c, &mut p, tol);
        if pending {
            if steps == 0 {
                for i in 0..nefc {
                    c.jaref[i] += new_shift[i] - shift[i];
                }
                update_constraint(d, &mut c);
                break;
            }
            shift.copy_from_slice(&new_shift);
            pending = false;
        }
        if outer >= prox_maxiter || p.iter >= m.opt.iterations {
            break;
        }
        let (next, imp, max_dshift) = prox_shift(d, &shift, c.scale);
        new_shift = next;
        let noslip_tol = m.opt.noslip_tolerance;
        if max_dshift == 0.0 || (noslip_tol >= 0.0 && imp < noslip_tol) {
            // Converged: to the full tolerance, if the last pass was not.
            if tol > full {
                tol = full;
                p.done = p.converged(&c, tol);
                p.prepare(m, d, &mut c, tol);
                if !p.done {
                    continue;
                }
            }
            break;
        }
        tol = if outer + 1 >= prox_maxiter || (noslip_tol > 0.0 && imp < 10.0 * noslip_tol) {
            full
        } else {
            full.max((0.1 * imp).min(1e-3))
        };
        // Shift, keeping the state the factor belongs to.
        p.oldstate.clone_from(&d.efc_state);
        let old_ncone = c.ncone;
        for i in 0..nefc {
            let ds = new_shift[i] - shift[i];
            if ds != 0.0 {
                c.jaref[i] -= ds;
            }
        }
        pending = true;
        update_constraint(d, &mut c);
        update_grad(d, &mut c);
        p.used_pred =
            p.ready && gradient(&c) >= tol && prox_predict(d, &mut c, &p.oldstate, old_ncone);
        if p.used_pred {
            p.done = false;
        } else {
            if p.ready {
                hessian_incremental(m, d, &mut c, &p.oldstate);
            }
            if p.ready || !newton {
                update_mgrad(d, &mut c, p.ready);
                p.done = p.converged(&c, tol);
            } else {
                p.done = false;
            }
            p.prepare(m, d, &mut c, tol);
        }
        // Done at a relaxed tolerance: so at the full one?
        if p.done && tol > full {
            tol = full;
            p.done = p.converged(&c, tol);
            p.prepare(m, d, &mut c, tol);
        }
        outer += 1;
    }
    d.solver_niter = p.iter;
    d.qacc = c.qacc;
}

/// Where a primal solve stands between passes: whether the Hessian has been
/// built, whether it has converged, its iterations, whether the search
/// direction was predicted with an older factor, and that factor's state.
struct Pass {
    newton: bool,
    ready: bool,
    done: bool,
    iter: usize,
    used_pred: bool,
    oldstate: Vec<EfcState>,
}

impl Pass {
    /// Whether the point meets `tol`: the duality gap's bound or Newton's
    /// decrement, and, but for plain CG, the gradient.
    fn converged(&self, c: &Ctx, tol: f64) -> bool {
        decrement(c) < tol && (!(self.newton || c.metric) || gradient(c) < tol)
    }

    /// Unless done, build Newton's Hessian if there is none yet
    /// (`primalInitNewton`) and search down the preconditioned gradient.
    fn prepare(&mut self, m: &Model, d: &Data, c: &mut Ctx, tol: f64) {
        if !self.done && self.newton && !self.ready {
            make_hessian(m, d, c);
            factorize_hessian(m, d, c, false);
            self.ready = true;
            update_mgrad(d, c, true);
            self.done = self.converged(c, tol);
        }
        if !self.done {
            descend(c);
        }
    }
}

/// The gradient's norm, scaled.
fn gradient(c: &Ctx) -> f64 {
    c.scale * mj_norm(&c.grad)
}

/// Half `gradᵀ·Mgrad`, scaled and kept from below zero.
fn decrement(c: &Ctx) -> f64 {
    (c.scale * mj_dot(&c.grad, &c.mgrad, c.nv) / 2.0).max(0.0)
}

fn descend(c: &mut Ctx) {
    c.search = c.mgrad.iter().map(|x| -x).collect();
}

/// Iterate to `tol` (`primalSolvePass`); the steps taken.
fn solve_pass(m: &Model, d: &mut Data, c: &mut Ctx, p: &mut Pass, tol: f64) -> usize {
    let (nv, nefc) = (c.nv, c.nefc);
    let mut steps = 0;
    while !p.done && p.iter < m.opt.iterations {
        let (alpha, improvement) = search(m, d, c, tol * m.opt.ls_tolerance);
        if alpha == 0.0 {
            // On a predicted direction: let the Hessian catch up, and retry.
            if p.used_pred {
                p.used_pred = false;
                hessian_incremental(m, d, c, &p.oldstate);
                update_mgrad(d, c, true);
                descend(c);
                continue;
            }
            break;
        }
        for i in 0..nv {
            c.qacc[i] += alpha * c.search[i];
            c.ma[i] += alpha * c.mv[i];
        }
        for i in 0..nefc {
            c.jaref[i] += alpha * c.jv[i];
        }
        let (gradold, mgradold) = (c.grad.clone(), c.mgrad.clone());
        let was_pred = std::mem::take(&mut p.used_pred);
        if !was_pred {
            p.oldstate.clone_from(&d.efc_state);
        }
        update_constraint(d, c);
        if p.newton {
            hessian_incremental(m, d, c, &p.oldstate);
        }
        update_grad(d, c);
        update_mgrad(d, c, p.newton);
        let improvement = c.scale * improvement;
        steps += 1;
        p.iter += 1;
        if (!was_pred && improvement > 0.0 && improvement < tol)
            || gradient(c) < tol
            || (p.newton && decrement(c) < tol)
        {
            break;
        }
        if p.newton {
            descend(c);
            continue;
        }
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
            let gn = mj_norm(&c.grad);
            let eta_k = -1.0 / (c.snorm * 0.01f64.min(gn)).max(MINVAL);
            eta_k.max(bhz)
        };
        for i in 0..nv {
            c.search[i] = -c.mgrad[i] + beta * c.search[i];
        }
    }
    steps
}

/// Whether any row is friction's (`primalHasFriction`).
fn has_friction(d: &Data) -> bool {
    d.nf > 0
        || d.efc_type[d.ne..]
            .iter()
            .any(|t| matches!(t, EfcType::ContactElliptic | EfcType::ContactPyramidal))
}

/// The friction rows' next reference shift, `R·f`: what their
/// regularization gave way (`primalProxShift`); the energy of its change
/// on active rows, scaled, and the largest change there.
fn prox_shift(d: &Data, shift: &[f64], scale: f64) -> (Vec<f64>, f64, f64) {
    let (n, f, r) = (d.efc_pos.len(), &d.efc_force, &d.efc_r);
    let mut new = vec![0.0; n];
    let (mut imp, mut md) = (0.0, 0.0f64);
    let mut moved = |i: usize, new: f64| {
        let ds = new - shift[i];
        if ds != 0.0 {
            md = md.max(ds.abs());
            imp += d.efc_d[i] * ds * ds;
        }
    };
    let active = |i: usize| matches!(d.efc_state[i], EfcState::Quadratic | EfcState::Cone);
    let contacts = d.ne + d.nf;
    for i in d.ne..contacts {
        new[i] = r[i] * f[i];
        if active(i) {
            moved(i, new[i]);
        }
    }
    let mut i = contacts;
    while i < n {
        match d.efc_type[i] {
            EfcType::ContactElliptic => {
                let dim = d.contacts[d.efc_id[i]].dim;
                for j in i + 1..i + dim {
                    new[j] = r[j] * f[j];
                    if active(i) {
                        moved(j, new[j]);
                    }
                }
                i += dim;
            }
            EfcType::ContactPyramidal => {
                // Each pair of edges' tangential part.
                let dim = d.contacts[d.efc_id[i]].dim;
                for e in (i..i + 2 * (dim - 1)).step_by(2) {
                    let diff = r[e] * (f[e] - f[e + 1]) / 2.0;
                    new[e] = diff;
                    new[e + 1] = -diff;
                    if active(e) || active(e + 1) {
                        moved(e, new[e]);
                        moved(e + 1, new[e + 1]);
                    }
                }
                i += 2 * (dim - 1);
            }
            _ => i += 1,
        }
    }
    (new, scale * imp / 2.0, md)
}

/// After a shift that took sticking rows out of the quadratic state, a
/// Newton direction from the factor before it, those rows' forces taken as
/// still linear (`primalProxPredict`); whether it descends.
fn prox_predict(d: &Data, c: &mut Ctx, oldstate: &[EfcState], old_ncone: usize) -> bool {
    let mut left = false;
    let correction: Vec<f64> = (0..c.nefc)
        .map(|i| {
            if oldstate[i] == EfcState::Quadratic && d.efc_state[i] != EfcState::Quadratic {
                left = true;
                -d.efc_d[i] * c.jaref[i] - d.efc_force[i]
            } else {
                0.0
            }
        })
        .collect();
    if !left {
        return false;
    }
    let rhs = mul_jt(d, c.nv, &correction);
    for i in 0..c.nv {
        c.grad[i] -= rhs[i];
    }
    let ncone = std::mem::replace(&mut c.ncone, old_ncone);
    update_mgrad(d, c, true);
    c.ncone = ncone;
    for i in 0..c.nv {
        c.grad[i] += rhs[i];
    }
    descend(c);
    mj_dot(&c.search, &c.grad, c.nv) < 0.0
}

/// `Y = J·L⁻ᵀ·D^-½`, the rows' Jacobian against the metric's factor
/// (`makeYNumeric`).
fn whitened(d: &Data) -> Vec<f64> {
    let (nv, n) = (d.qacc.len(), d.efc_pos.len());
    let (qld, _) = super::efm::factor(d);
    let sqrt_inv_d: Vec<f64> = (0..nv).map(|i| 1.0 / qld[i * nv + i].sqrt()).collect();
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
                    x[c] -= qld[i * nv + c] * xi;
                }
            }
        }
        for i in 0..nv {
            x[i] *= sqrt_inv_d[i];
        }
    }
    y
}

/// Which dofs each row of `Y` holds, when it is sparse: J's, and the
/// ancestors M couples them to.
fn whitened_cols(d: &Data) -> Vec<Vec<bool>> {
    let nv = d.qacc.len();
    (0..d.efc_pos.len())
        .map(|r| {
            let mut row = vec![false; nv];
            for &c in &d.efc_cols[r] {
                row[c] = true;
                for &a in &d.m_rows[c] {
                    row[a] = true;
                }
            }
            row
        })
        .collect()
}

/// The rows' inverse inertia worked out rather than estimated
/// (`diagexact`): the square of each row of `Y`.
pub fn diag_exact(d: &Data) -> Vec<f64> {
    let nv = d.qacc.len();
    let y = whitened(d);
    let rows = y.chunks(nv);
    if !d.jac_sparse {
        return rows.map(|r| mj_dot(r, r, nv)).collect();
    }
    rows.zip(whitened_cols(d))
        .map(|(r, cols)| {
            let held: Vec<f64> = (0..nv).filter(|&k| cols[k]).map(|k| r[k]).collect();
            mj_dot(&held, &held, held.len())
        })
        .collect()
}

/// `A·R = Y·Yᵀ + R` (`makeARNumeric`), the dual's matrix, in MuJoCo's
/// order.
fn ar_matrix(d: &Data) -> Vec<f64> {
    let (nv, n) = (d.qacc.len(), d.efc_pos.len());
    let y = whitened(d);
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

/// Where a row of AR meets the forces: the columns it holds, the first
/// `packed` of them summed in four lanes, the rest after them.
struct ArDot {
    /// Column and lane.
    cols: Vec<(usize, usize)>,
    packed: usize,
    /// The rest are added up before they join the lanes' sum (`mju_dot`),
    /// not one by one (`mju_dotSparse`).
    tail_first: bool,
}

/// How MuJoCo lays out AR's rows. Dense, they span the whole problem's
/// `nefc` rows even when an island is solved (`whole`: the island's rows
/// there, and their number), so a row's lane is its place in the whole.
/// Sparse, a row holds the rows it shares a dof of `Y = J·M^-½` with.
fn ar_dots(d: &Data, whole: Option<(&[usize], usize)>) -> Vec<ArDot> {
    let n = d.efc_pos.len();
    if !d.jac_sparse {
        let place = |c: usize| whole.map_or(c, |(rows, _)| rows[c]);
        let end = whole.map_or(n, |(_, nefc)| nefc) & !3;
        let packed = (0..n).filter(|&c| place(c) < end).count();
        return (0..n)
            .map(|_| ArDot {
                cols: (0..n).map(|c| (c, place(c) % 4)).collect(),
                packed,
                tail_first: true,
            })
            .collect();
    }
    let nv = d.qacc.len();
    let y = whitened_cols(d);
    (0..n)
        .map(|r| {
            let cols: Vec<(usize, usize)> = (0..n)
                .filter(|&c| c == r || (0..nv).any(|k| y[r][k] && y[c][k]))
                .enumerate()
                .map(|(at, c)| (c, at % 4))
                .collect();
            let packed = cols.len() & !3;
            ArDot {
                cols,
                packed,
                tail_first: false,
            }
        })
        .collect()
}

impl ArDot {
    fn dot(&self, row: &[f64], force: &[f64]) -> f64 {
        let mut lanes = [0.0; 4];
        for &(c, lane) in &self.cols[..self.packed] {
            lanes[lane] += row[c] * force[c];
        }
        let mut res = (lanes[0] + lanes[2]) + (lanes[1] + lanes[3]);
        let rest = self.cols[self.packed..]
            .iter()
            .map(|&(c, _)| row[c] * force[c]);
        if self.tail_first {
            res += rest.fold(0.0, |a, x| a + x);
        } else {
            for x in rest {
                res += x;
            }
        }
        res
    }
}

/// The dual residual of rows `i..i+dim` (`residual`): `b + AR·f`, less
/// `R·f` when asked.
fn residual(
    d: &Data,
    (ar, dots): (&[f64], &[ArDot]),
    force: &[f64],
    i: usize,
    dim: usize,
    sub_r: bool,
) -> [f64; 6] {
    let n = force.len();
    let mut res = [0.0; 6];
    for j in 0..dim {
        res[j] = d.efc_b[i + j] + dots[i + j].dot(&ar[(i + j) * n..], force);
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
/// multiplier (`mju_QCQP2`, `mju_QCQP3`, `mju_QCQP`); whether the
/// constraint is active.
fn qcqp(res: &mut [f64], a: &[f64], b: &[f64], d: &[f64], r: f64) -> bool {
    let n = b.len();
    res.fill(0.0);
    if !(r > 0.0) {
        return false;
    }
    // Scaled, so that the constraint is `xᵀx ≤ r²`.
    let b: Vec<f64> = (0..n).map(|i| b[i] * d[i]).collect();
    let a: Vec<f64> = (0..n * n).map(|k| a[k] * d[k / n] * d[k % n]).collect();
    let solved = match n {
        2 => qcqp_newton(r, |la| qcqp2(&a, &b, la)),
        3 => qcqp_newton(r, |la| qcqp3(&a, &b, la)),
        _ => qcqp_newton(r, |la| {
            let mut ala = a.clone();
            for i in 0..n {
                ala[i * (n + 1)] += la;
            }
            if chol_factor(&mut ala, n, 1e-10) < n {
                return None;
            }
            let mut v = [0.0; 5];
            for (x, y) in v.iter_mut().zip(chol_solve(&ala, &b, n)) {
                *x = -y;
            }
            let vpv = mj_dot(&v, &chol_solve(&ala, &v[..n], n), n);
            Some((v, mj_dot(&v, &v, n), vpv))
        }),
    };
    let Some((v, active)) = solved else {
        return false;
    };
    for i in 0..n {
        res[i] = v[i] * d[i];
    }
    active
}

/// Newton on `1/r − 1/‖v(λ)‖`, given `v = −(A + λ)⁻¹·b`, `‖v‖²` and
/// `vᵀ·(A + λ)⁻¹·v` at a multiplier, or nothing where that is singular.
fn qcqp_newton(
    r: f64,
    at: impl Fn(f64) -> Option<([f64; 5], f64, f64)>,
) -> Option<([f64; 5], bool)> {
    // Relative, on `‖v‖²`.
    const TOL: f64 = 1e-10;
    let r2 = r * r;
    let (mut la, mut active, mut v) = (0.0, false, [0.0; 5]);
    for _ in 0..20 {
        let (nrm2, vpv);
        (v, nrm2, vpv) = at(la)?;
        if nrm2 <= r2 {
            break;
        }
        active = true;
        if nrm2 <= r2 * (1.0 + TOL) || !(vpv > 0.0) {
            break;
        }
        let next = la + (nrm2 / vpv) * ((nrm2.sqrt() - r) / r);
        if !(next > la) || !next.is_finite() {
            break;
        }
        la = next;
    }
    Some((v, active))
}

fn qcqp2(a: &[f64], b: &[f64], la: f64) -> Option<([f64; 5], f64, f64)> {
    let (a11, a22, a12) = (a[0], a[3], a[1]);
    let det = (a11 + la) * (a22 + la) - a12 * a12;
    if det < 1e-10 {
        return None;
    }
    let detinv = 1.0 / det;
    let p11 = (a22 + la) * detinv;
    let p22 = (a11 + la) * detinv;
    let p12 = -a12 * detinv;
    let v1 = -p11 * b[0] - p12 * b[1];
    let v2 = -p12 * b[0] - p22 * b[1];
    let (s1, s2) = (v1 * v1, v2 * v2);
    let vpv = p11 * s1 + 2.0 * p12 * v1 * v2 + p22 * s2;
    Some(([v1, v2, 0.0, 0.0, 0.0], s1 + s2, vpv))
}

fn qcqp3(a: &[f64], b: &[f64], la: f64) -> Option<([f64; 5], f64, f64)> {
    let (a11, a22, a33, a12, a13, a23) = (a[0], a[4], a[8], a[1], a[2], a[5]);
    let mut p11 = (a22 + la) * (a33 + la) - a23 * a23;
    let mut p22 = (a11 + la) * (a33 + la) - a13 * a13;
    let mut p33 = (a11 + la) * (a22 + la) - a12 * a12;
    let mut p12 = a13 * a23 - a12 * (a33 + la);
    let mut p13 = a12 * a23 - a13 * (a22 + la);
    let mut p23 = a12 * a13 - a23 * (a11 + la);
    let det = (a11 + la) * p11 + a12 * p12 + a13 * p13;
    if det < 1e-10 {
        return None;
    }
    let detinv = 1.0 / det;
    for p in [&mut p11, &mut p22, &mut p33, &mut p12, &mut p13, &mut p23] {
        *p *= detinv;
    }
    let v1 = -p11 * b[0] - p12 * b[1] - p13 * b[2];
    let v2 = -p12 * b[0] - p22 * b[1] - p23 * b[2];
    let v3 = -p13 * b[0] - p23 * b[1] - p33 * b[2];
    let (s1, s2, s3) = (v1 * v1, v2 * v2, v3 * v3);
    let vpv =
        p11 * s1 + p22 * s2 + p33 * s3 + 2.0 * (p12 * v1 * v2 + p13 * v1 * v3 + p23 * v2 * v3);
    Some(([v1, v2, v3, 0.0, 0.0], s1 + s2 + s3, vpv))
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
fn pgs(m: &Model, d: &mut Data, whole: Option<(&[usize], usize)>) {
    let n = d.efc_pos.len();
    let ar = ar_matrix(d);
    let dots = ar_dots(d, whole);
    let (ne, nf) = (d.ne, d.nf);
    let floss = d.efc_frictionloss.clone();
    let arinv: Vec<f64> = (0..n).map(|i| 1.0 / ar[i * n + i]).collect();
    let scale = inertia_scale(d);
    let mut blocks = Vec::new();
    let mut c = 0;
    while c < n {
        blocks.push(c);
        c += match d.efc_type[c] {
            EfcType::ContactElliptic => d.contacts[d.efc_id[c]].dim,
            EfcType::FrictionCapstan => super::capstan::block(d, c).m,
            _ => 1,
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
            let mut i = ne;
            while i < ne + nf {
                if d.efc_type[i] == EfcType::FrictionCapstan {
                    // (`pgsProjectCapstan`)
                    let b = super::capstan::block(d, i);
                    let neg: Vec<f64> = force[i..i + b.m].iter().map(|f| -f).collect();
                    match b.project_strict(&neg, &[1.0; super::capstan::MAX]) {
                        Some((f, _)) => force[i..i + b.m].copy_from_slice(&f[..b.m]),
                        None => force[i..i + b.m].copy_from_slice(&prev[i..i + b.m]),
                    }
                    i += b.m;
                    continue;
                }
                force[i] = force[i].clamp(-floss[i], floss[i]);
                i += 1;
            }
            let mut i = ne + nf;
            while i < n {
                let dim = dim_of(d, i);
                let elliptic = d.efc_type[i] == EfcType::ContactElliptic;
                // (Only an elliptic row's id is a contact's.)
                let mu = if elliptic {
                    d.contacts[d.efc_id[i]].friction
                } else {
                    [0.0; 5]
                };
                project_cone(&mut force[i..i + dim], &mu[..dim - 1], elliptic);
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
            if d.efc_type[i] == EfcType::FrictionCapstan {
                improvement += pgs_capstan(d, (&ar, &dots), &mut force, i);
                continue;
            }
            let dim = dim_of(d, i);
            let res = residual(d, (&ar, &dots), &force, i, dim, false);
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
        // One plain sweep (beta 0) after a restart before extrapolating again.
        if restart {
            nest_k = 1;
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

/// One tendon's frictional bends in the PGS sweep (`pgsUpdateCapstan`): the
/// block's matrix bounded by a diagonal, and the exact projection under
/// it; by how much the cost fell.
fn pgs_capstan(d: &Data, (ar, dots): (&[f64], &[ArDot]), force: &mut [f64], i: usize) -> f64 {
    let b = super::capstan::block(d, i);
    let m = b.m;
    let n = force.len();
    let res: Vec<f64> = (i..i + m)
        .map(|r| d.efc_b[r] + dots[r].dot(&ar[r * n..], force))
        .collect();
    let old = force[i..i + m].to_vec();
    let a = extract_block(d, ar, i, m, false);
    let sq: Vec<f64> = (0..m).map(|r| a[r * (m + 1)].sqrt()).collect();
    let mut rsum = vec![0.0; m];
    for r in 0..m {
        for j in 0..r {
            let sym = a[r * m + j] / 2.0 + a[j * m + r] / 2.0;
            let ac = (sym.abs() / sq[r].min(sq[j])) / sq[r].max(sq[j]);
            rsum[r] += ac;
            rsum[j] += ac;
        }
    }
    let diag: Vec<f64> = (0..m)
        .map(|r| {
            let aii = a[r * (m + 1)];
            if rsum[r] > 0.0 {
                aii * (1.0 + 1e-12) * (1.0 + rsum[r])
            } else {
                aii
            }
        })
        .collect();
    let shift: Vec<f64> = (0..m).map(|r| res[r] - diag[r] * old[r]).collect();
    let Some((f, t)) = b.project_strict(&shift, &diag) else {
        return 0.0;
    };
    let df: Vec<f64> = (0..m).map(|r| f[r] - old[r]).collect();
    if !(0..m).any(|r| df[r].abs() > 4.0 * f64::EPSILON * t[r].abs().max(t[r + 1].abs())) {
        return 0.0;
    }
    force[i..i + m].copy_from_slice(&f[..m]);
    let mut qd = 0.0;
    for r in 0..m {
        qd += diag[r] * df[r] * df[r];
    }
    (qd - mul_vec_mat_vec(&df, &a, &df, m) / 2.0).max(qd / 2.0)
}

/// MuJoCo's no-slip pass (`solNoSlip`): the friction rows re-solved on
/// the dual without regularization, normal forces held — dry friction by
/// clamping, pyramid edge pairs by their split, elliptic friction by its
/// QCQP.
fn noslip(m: &Model, d: &mut Data, whole: Option<(&[usize], usize)>) {
    let n = d.efc_pos.len();
    let (ne, nf) = (d.ne, d.nf);
    let ar = ar_matrix(d);
    let dots = ar_dots(d, whole);
    let arinv: Vec<f64> = (0..n)
        .map(|i| 1.0 / (ar[i * (n + 1)] - d.efc_r[i]).max(MINVAL))
        .collect();
    let scale = inertia_scale(d);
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
            if d.efc_type[i] == EfcType::FrictionCapstan {
                continue;
            }
            let res = residual(d, (&ar, &dots), &force, i, 1, true);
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
                        let res = residual(d, (&ar, &dots), &force, j, 2, true);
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
                    let res = residual(d, (&ar, &dots), &force, i + 1, k, true);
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
