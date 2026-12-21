//! MuJoCo 4's discrete integrator's effective metric (`engine_metric.c`):
//! the stiffness and damping of joints, tendons, actuators, fluids and
//! flexes are folded into the metric the constraint solver works in,
//! `M̃ = M + h·D + h²·K`, so a stiff spring or flex steps stably. The
//! solver measures `M̃·a` instead of `M·a`, the smooth force is
//! shifted by `c = −h·∂²V/∂q²·v`, constraint rows are implicit too
//! (`constraint::regularize`), and the integrator takes the solver's
//! acceleration as it is.
//!
//! The flexes' stiffness itself is [`efm_flex`](super::efm_flex)'s: assembled
//! over the dofs where every point slides freely along three axes, or under
//! Newton's method whatever the points hang on; an operator otherwise.

use super::efm_flex::{self, Op};
use super::flex::Flex;
use super::math::*;
use super::model::*;
use super::sparse;
use super::{rod, tendon, Data};
use std::sync::{Arc, OnceLock};
use threers::loaders::robot::{Integrator, SolverKind};

/// A compressed-row matrix over the dofs.
#[derive(Debug, Clone, Default)]
pub struct Csr {
    pub rownnz: Vec<usize>,
    pub rowadr: Vec<usize>,
    pub colind: Vec<usize>,
    pub val: Vec<f64>,
}

/// One rank-one term `scale·rᵀ·r` of the metric (`mjEffRank1`): a tendon's
/// or an actuator's, over its Jacobian row's columns, stored zeros included.
#[derive(Debug, Clone, Default)]
pub struct Rank1 {
    pub cols: Vec<usize>,
    pub val: Vec<f64>,
    pub scale: f64,
}

/// The terms of IPC's friction summed (`efm_conK`): the lower triangle of
/// `Σ scale·rᵀ·r` by rows, each one's diagonal last, and how many entries
/// the terms that rub have of their own.
#[derive(Debug, Clone, Default)]
struct ConK {
    rows: Vec<Vec<(usize, f64)>>,
    nnz: usize,
    raw: usize,
}

impl ConK {
    fn new(nv: usize, con: &[Rank1]) -> ConK {
        // A pair's two tangents go together, and pairs over the same dofs.
        let mut groups: Vec<(&[usize], Vec<&[Rank1]>)> = Vec::new();
        let mut index = std::collections::HashMap::new();
        let mut i = 0;
        while i < con.len() {
            let n = if con.get(i + 1).is_some_and(|r| r.cols == con[i].cols) {
                2
            } else {
                1
            };
            let cols = &con[i].cols[..];
            let g = *index.entry(cols).or_insert_with(|| {
                groups.push((cols, Vec::new()));
                groups.len() - 1
            });
            groups[g].1.push(&con[i..i + n]);
            i += n;
        }
        let mut pattern = vec![std::collections::BTreeSet::new(); nv];
        for (cols, _) in &groups {
            for (p, &c) in cols.iter().enumerate() {
                pattern[c].extend(&cols[..=p]);
            }
        }
        let mut rows: Vec<Vec<(usize, f64)>> = pattern
            .into_iter()
            .map(|s| s.into_iter().map(|c| (c, 0.0)).collect())
            .collect();
        for (cols, pairs) in groups {
            let n = cols.len();
            let mut add = |p: usize, q: usize, v: f64| {
                let row = &mut rows[cols[p]];
                let at = row.partition_point(|e| e.0 < cols[q]);
                row[at].1 += v;
            };
            let term = |pair: &[Rank1], sink: &mut dyn FnMut(usize, usize, f64)| {
                let act: Vec<&Rank1> = pair.iter().filter(|r| r.scale > 0.0).collect();
                for p in 0..n {
                    for q in 0..=p {
                        match act[..] {
                            [] => {}
                            [a] => sink(p, q, (a.scale * a.val[p]) * a.val[q]),
                            [a, b, ..] => sink(
                                p,
                                q,
                                (a.scale * a.val[p]) * a.val[q] + (b.scale * b.val[p]) * b.val[q],
                            ),
                        }
                    }
                }
            };
            if let [pair] = pairs[..] {
                term(pair, &mut add);
                continue;
            }
            let mut sum = vec![0.0; n * n];
            for pair in pairs {
                term(pair, &mut |p, q, v| sum[p * n + q] += v);
            }
            for p in 0..n {
                for q in 0..=p {
                    add(p, q, sum[p * n + q]);
                }
            }
        }
        ConK {
            nnz: rows.iter().map(|r| r.len()).sum(),
            raw: con
                .iter()
                .filter(|r| r.scale > 0.0)
                .map(|r| r.cols.len())
                .sum(),
            rows,
        }
    }
}

/// How much of the smooth acceleration the constraint solver can do without
/// (`mj_effSkipQaccSmooth`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Skip {
    /// None: it is worked out whole.
    #[default]
    None,
    /// All of it: constraints reach every awake dof.
    All,
    /// That of the constrained islands; the backbone alone solves the rest.
    Constrained,
}

/// This step's metric (`d->efm_*`).
#[derive(Debug, Clone, Default)]
pub struct Efm {
    /// The smooth-force shift `c`, and the actuators' part of it, which
    /// waits for their forces (`efm_ca`).
    pub c: Vec<f64>,
    pub ca: Option<Vec<f64>>,
    /// `h` times the joint springs' stiffness, by dof.
    pub ck: Vec<f64>,
    /// `h·D + h²·K` of the joints, by dof.
    diag: Option<Vec<f64>>,
    /// What the backbone's diagonal adds to M's (`efm_sdiag`).
    pub sdiag: Option<Vec<f64>>,
    /// `−h` times the fluid drag's velocity derivative, in M's lower pattern,
    /// laid out as M (`efm_fluid`).
    fluid: Option<Vec<f64>>,
    /// The tendons with metric terms, and each one's `h²·k + h·b`.
    tendons: Vec<(usize, f64)>,
    /// The actuators with metric terms this step (`nefmA`).
    nact: usize,
    /// The tendons' and actuators' terms, once the actuators' are known, then
    /// the rods' twisting; how many are the former's.
    rank1: Vec<Rank1>,
    ncoupling: usize,
    /// The terms between the twist angles of rods' hinges, and the chains of
    /// those angles that a tridiagonal solve covers.
    twist: Vec<Rank1>,
    chains: Vec<Chain>,
    /// IPC's friction for the step: each pair's two tangents in turn, and
    /// their sum.
    pub con: Vec<Rank1>,
    con_k: ConK,
    /// Particle flexes' SPH viscosity: each pair's coefficient and row
    /// (`efm_visc_ind`, `efm_visc_val`), rank-one damping terms after the
    /// twist's.
    pub visc: Vec<(f64, Vec<usize>, Vec<f64>)>,
    /// The factor of the backbone, M with every term's diagonal (`qH`,
    /// `qHDiagInv`), laid out as `qld`.
    pub qh: Option<(Vec<f64>, Vec<f64>)>,
    /// `K`, the flexes' assembled stiffness; empty without any.
    pub k: Csr,
    /// `K` was pulled back through Jacobians (`EFM_ACTIVE_GENERAL`).
    general: bool,
    /// The flexes not in `K`, as operators, each with its flex's index.
    ops: Vec<(usize, Op)>,
    /// The first dof of each free point's three in `K` (`efm_dofid`).
    pub dofid: Vec<usize>,
    /// The sparse factor serves this step (`effCholApplies`), and some pair
    /// of points shares a block in it.
    cholesky: bool,
    edges: bool,
    /// That factor, once asked for, and the covered points' dofs here.
    chol: OnceLock<Option<Arc<Chol>>>,
    chol_dof: Vec<usize>,
    /// Cut down to an island that is not the whole problem.
    island: bool,
    /// The solver does not split into islands (`mj_effCGMonolithic`).
    pub monolithic: bool,
    /// What of the smooth acceleration is left out, the solver starting
    /// there from the last step's alone.
    pub skip: Skip,
}

/// A rod's twist angles in order, each a tree of one dof, and the entries of
/// the metric between neighbours (`effTwistChain`).
#[derive(Debug, Clone)]
struct Chain {
    dofs: Vec<usize>,
    off: Vec<f64>,
}

/// What of the metric is fixed with the model: the assembled stiffness's
/// pattern, and how its sparse factor is laid out.
#[derive(Debug, Clone, Default)]
pub struct EfmConst {
    pattern: efm_flex::Pattern,
    /// Free points' first dofs in elimination order (`efmC_perm`); empty
    /// when the sparse factor does not apply.
    pub perm: Vec<usize>,
    /// By flex, the pairs of free points the factor keeps a block for
    /// (`effCholGraph`), by their first dofs.
    pairs: Vec<Vec<[usize; 2]>>,
}

/// `mj_isMetric`.
pub fn is_metric(m: &Model) -> bool {
    m.opt.integrator == Integrator::Discrete
}
/// `mj_effFlexDamping`.
pub fn damping(f: &Flex) -> f64 {
    f.damping.max(0.0)
}

/// Whether tendons and actuators enter the metric (`mj_effCouplings`): not
/// under PGS, which can only factor the backbone.
pub fn couplings(m: &Model) -> bool {
    is_metric(m) && m.opt.solver != SolverKind::PGS
}

/// `mj_effTendonPossible`.
pub fn tendon_possible(m: &Model, t: usize) -> bool {
    let t = &m.tendons[t];
    (m.opt.spring && (t.stiffness != 0.0 || t.stiffness_poly != [0.0; 2]))
        || (m.opt.damper && (t.damping != 0.0 || t.damping_poly != [0.0; 2]))
}

/// `mj_effActuatorPossible`.
pub fn actuator_possible(m: &Model, i: usize) -> bool {
    let a = &m.actuators[i];
    m.opt.actuation
        && (!matches!(a.bias, Bias::None | Bias::User)
            || matches!(
                a.gain,
                Gain::Affine(_) | Gain::So3(_) | Gain::Muscle(_) | Gain::DcMotor(_)
            ))
}
/// Whether the discrete integrator can step this model here: MuJoCo's own
/// refusals (`mj_checkDiscrete`) and what of the metric is not ported.
pub fn check(m: &Model) -> Result<(), String> {
    if !is_metric(m) {
        if m.flexes.iter().any(|f| f.neo_hookean()) {
            return Err("stable Neo-Hookean elasticity requires integrator='discrete'".to_string());
        }
        return Ok(());
    }
    let o = &m.opt;
    for f in m.flexes.iter().filter(|f| !f.rigid) {
        if f.edge_stiffness != 0.0 || f.edge_damping != 0.0 {
            return Err(format!(
                "flex '{}' has edge stiffness or damping, which is not supported by integrator='discrete'",
                f.name
            ));
        }
        if !f.stiff_possible() {
            continue;
        }
        if o.solver == SolverKind::PGS || (o.noslip_iterations > 0 && !o.primalnoslip) {
            return Err(format!(
                "flex '{}': PGS and noslip are not supported with an elastic flex under integrator='discrete'",
                f.name
            ));
        }
        if o.sleep && !o.island {
            return Err(format!(
                "flex '{}': sleeping an elastic flex under integrator='discrete' needs islands",
                f.name
            ));
        }
        if f.order > 0 && f.cage.is_none() && (f.shell || !f.shell_bending.is_empty()) {
            return Err(format!(
                "integrator='discrete' is not supported with flex '{}', an interpolated shell without a cage",
                f.name
            ));
        }
    }
    Ok(())
}

/// The stiffness's pattern, and its factor's order and blocks
/// (`mj_effCholSetConst`).
pub fn set_const(m: &mut Model) {
    m.efm = None;
    if !is_metric(m) || check(m).is_err() || m.nv == 0 {
        return;
    }
    let mut e = EfmConst {
        pattern: efm_flex::pattern(m),
        ..Default::default()
    };
    e.pairs = m.flexes.iter().map(|f| factor_pairs(m, f)).collect();
    // The factor serves rods and cloths alone (`effCholDimOk`); solids take
    // part in the order, which Newton's Hessian can reuse. So do the points
    // of flexes held by their edges' equality.
    if !m.flexes.iter().any(efm_flex::interp_processed) {
        let mut held: Vec<bool> = e.pattern.rows.rownnz.iter().map(|n| *n > 0).collect();
        for f in m
            .flexes
            .iter()
            .filter(|f| f.edge_equality == 1 && f.order == 0 && !f.rigid && f.dim >= 2)
        {
            for b in f
                .vertbody
                .iter()
                .map(|&b| &m.bodies[b])
                .filter(|b| b.dofnum == 3)
            {
                held[b.dofadr..b.dofadr + 3].fill(true);
            }
        }
        let dofid = covered(m, |i| held[i]);
        let nb = dofid.len();
        if nb > 0 {
            let mut blk = vec![usize::MAX; m.nv];
            for (k, &i) in dofid.iter().enumerate() {
                blk[i] = k;
            }
            let words = nb.div_ceil(64);
            let mut adj = vec![0u64; nb * words];
            let mut pair = |a: usize, b: usize| {
                if a != usize::MAX && b != usize::MAX && a != b {
                    adj[a * words + (b >> 6)] |= 1 << (b & 63);
                    adj[b * words + (a >> 6)] |= 1 << (a & 63);
                }
            };
            let r = &e.pattern.rows;
            for (k, &i) in dofid.iter().enumerate() {
                for &c in &r.colind[r.rowadr[i]..r.rowadr[i] + r.rownnz[i]] {
                    pair(k, blk[c]);
                }
            }
            for &[a, b] in e.pairs.iter().flatten() {
                pair(blk[a], blk[b]);
            }
            if let Some((p, _)) = sparse::min_degree(&mut adj, nb, &vec![1; nb], 0) {
                e.perm = vec![0; nb];
                for (k, &p) in p.iter().enumerate() {
                    e.perm[p] = dofid[k];
                }
            }
        }
    }
    m.efm = Some(e);
}

/// `effCoveredBlocks`: the first dofs of the free points with a row.
fn covered(m: &Model, row: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < m.nv {
        if row(i) && efm_flex::simple_triple(m, i) {
            out.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    out
}

/// The scales of a flex's `K`: `h²` and `h`, each while its force is on.
pub fn scales(m: &Model) -> (f64, f64) {
    let h = m.opt.timestep;
    (
        if m.opt.spring { h * h } else { 0.0 },
        if m.opt.damper { h } else { 0.0 },
    )
}

/// `effCholBendFlaps`: whether a cloth bends stiffly enough, next to its
/// points' masses, for its factor to couple points across a triangle's edge.
fn bend_flaps(m: &Model, f: &Flex) -> bool {
    if !efm_flex::bends(f) {
        return false;
    }
    let (s1, s2) = scales(m);
    let scale = s1 + s2 * damping(f);
    if scale <= 0.0 {
        return false;
    }
    let g = efm_flex::mesh(f);
    let ne = g.edges.len();
    let m0 = |v: i64| {
        let b = &m.bodies[g.bodies[v as usize]];
        if b.dofnum == 3 {
            m.dof_m0[b.dofadr]
        } else {
            0.0
        }
    };
    for t in 0..g.elem.len() / 3 {
        let mt = &f.bending[ne + 6 * t..ne + 6 * t + 6];
        let l: [f64; 3] = std::array::from_fn(|k| g.rest[g.elemedge[3 * t + k]]);
        let two_a_sq = ((l[0] + l[1] + l[2]) / 4.0)
            * (-l[0] + l[1] + l[2])
            * (l[0] - l[1] + l[2])
            * (l[0] + l[1] - l[2]);
        if two_a_sq <= MINVAL * MINVAL {
            continue;
        }
        for k in 0..3 {
            let flap = g.flaps[g.elemedge[3 * t + k]];
            if flap[1] == -1 {
                continue;
            }
            let q = scale * 2.0 * mt[[0, 3, 5][k]].abs() * (l[k] * l[k]) / two_a_sq;
            let (a, b) = (m0(flap[0]), m0(flap[1]));
            let mmin = if a > 0.0 && b > 0.0 {
                a.min(b)
            } else {
                a.max(b)
            };
            if mmin > 0.0 && q > 0.05 * mmin {
                return true;
            }
        }
    }
    false
}

/// The pairs of a flex's points the sparse factor keeps a block for: along
/// its edges, across a rod's hinges, and across triangles that bend stiffly.
fn factor_pairs(m: &Model, f: &Flex) -> Vec<[usize; 2]> {
    let mut out = Vec::new();
    let g = efm_flex::mesh(f);
    if f.order > 0 && f.cage.is_none() {
        return out;
    }
    // (A pinned vertex's body is the world, or welded to it.)
    let dof = |v: usize| {
        let b = &m.bodies[g.bodies[v]];
        (b.dofnum == 3).then_some(b.dofadr)
    };
    let mut pair = |a: usize, b: usize| {
        if let (Some(a), Some(b)) = (dof(a), dof(b))
            && a != b
        {
            out.push([a, b]);
        }
    };
    for ed in g.edges {
        pair(ed[0], ed[1]);
    }
    if efm_flex::rod_active(f) {
        for v in efm_flex::hinge_verts(f) {
            pair(v[0], v[2]);
            if let [a, b, _, c] = v[..] {
                pair(b, c);
                pair(a, c);
            }
        }
    } else if bend_flaps(m, f) {
        for t in 0..g.elem.len() / 3 {
            let p = efm_flex::bend_patch(&g, t);
            for i in 0..p.len() {
                for j in i + 1..p.len() {
                    pair(p[i], p[j]);
                }
            }
        }
    }
    out
}

/// The dofs that are awake, when some are not (`sleep_filter`).
fn awake_dofs(m: &Model, d: &Data) -> Option<Vec<bool>> {
    super::sleep::filtering(m, d)
        .then(|| (0..m.nv).map(|i| d.tree_awake[m.dof_treeid[i]]).collect())
}

/// Whether a flex is left out of the step, asleep.
fn asleep(m: &Model, d: &Data, fi: usize) -> bool {
    super::sleep::filtering(m, d) && super::sleep::flex(m, d, fi) != super::sleep::State::Awake
}

/// The rods whose twist angles are in the metric.
fn twisted<'a>(m: &'a Model, d: &'a Data) -> impl Iterator<Item = usize> + 'a {
    (0..m.flexes.len()).filter(move |&fi| {
        let f = &m.flexes[fi];
        (m.opt.spring || m.opt.damper)
            && couplings(m)
            && !f.rigid
            && rod::has_twist(f)
            && !asleep(m, d, fi)
    })
}

/// `effTwistHinge`: the twist dofs of a hinge's two edges, and the scale of
/// its term `(v₁ − v₀)²`; none without one.
fn twist_hinge(
    m: &Model,
    fi: usize,
    h: usize,
    s1: f64,
    s2: f64,
) -> Option<(f64, [Option<usize>; 2])> {
    let f = &m.flexes[fi];
    let scale = (s1 + s2 * damping(f)) * 2.0 * f.rod[1 + rod::HINGE * h + 8];
    let dofs = [h, h + 1].map(|e| rod::chain_twist_jnt(m, fi, e).map(|j| m.joints[j].dofadr));
    (scale > 0.0 && dofs != [None, None]).then_some((scale, dofs))
}

/// `effTwistChain`, with the entries between neighbours.
fn twist_chain(m: &Model, fi: usize) -> Option<Chain> {
    let f = &m.flexes[fi];
    let (s1, s2) = scales(m);
    let nhinge = f.rod[0] as usize;
    if s1 + s2 * damping(f) <= 0.0 || nhinge == 0 {
        return None;
    }
    let dofs: Vec<Option<usize>> = (0..=nhinge)
        .map(|e| rod::chain_twist_jnt(m, fi, e).map(|j| m.joints[j].dofadr))
        .collect();
    let e0 = dofs.iter().position(|x| x.is_some())?;
    let e1 = dofs.iter().rposition(|x| x.is_some())?;
    let dofs = dofs[e0..=e1]
        .iter()
        .copied()
        .collect::<Option<Vec<usize>>>()?;
    if dofs
        .iter()
        .any(|&i| !m.dof_ancestors[i].is_empty() || m.tree_dofnum[m.dof_treeid[i]] != 1)
    {
        return None;
    }
    let off = (e0..e1)
        .map(|h| -twist_hinge(m, fi, h, s1, s2).map_or(0.0, |x| x.0))
        .collect();
    Some(Chain { dofs, off })
}

/// This step's metric (`mj_effBuild`), or none.
pub fn build(m: &Model, d: &mut Data) {
    d.efm = None;
    if !is_metric(m) || m.nv == 0 || d.ntree_awake == 0 {
        return;
    }
    let mut e = Efm {
        c: vec![0.0; m.nv],
        ..Default::default()
    };
    let any_diag = diag_stiff(m, d, &mut e);
    if couplings(m) {
        e.tendons = (0..m.tendons.len())
            .filter(|&t| {
                tendon_possible(m, t)
                    && (!super::sleep::filtering(m, d)
                        || super::sleep::tendon(m, d, t) != super::sleep::State::Asleep)
            })
            .map(|t| (t, 0.0))
            .collect();
        let filter = super::sleep::filtering(m, d);
        let any = (0..m.actuators.len()).any(|i| {
            actuator_possible(m, i)
                && (!filter || super::sleep::actuator(m, d, i) != super::sleep::State::Asleep)
        });
        e.ca = any.then(|| vec![0.0; m.nv]);
    }
    let (s1, s2) = scales(m);
    let mut any_twist = false;
    for fi in twisted(m, d) {
        any_twist = true;
        for h in 0..m.flexes[fi].rod[0] as usize {
            let Some((scale, [a, b])) = twist_hinge(m, fi, h, s1, s2) else {
                continue;
            };
            let mut entries: Vec<(usize, f64)> = a
                .map(|i| (i, -1.0))
                .into_iter()
                .chain(b.map(|i| (i, 1.0)))
                .collect();
            entries.sort_by_key(|x| x.0);
            let (cols, val) = entries.into_iter().unzip();
            e.twist.push(Rank1 { cols, val, scale });
        }
        e.chains.extend(twist_chain(m, fi));
    }
    let any_damp = m.opt.damper
        && m.dofs
            .iter()
            .any(|f| f.damping > 0.0 || f.damping_poly != [0.0; 2]);
    let o = &m.opt;
    if (o.spring || o.damper) && (o.viscosity > 0.0 || o.density > 0.0) {
        e.fluid = Some(vec![0.0; m.nv * m.nv]);
    }
    if m.opt.damper && couplings(m) {
        e.visc = super::sph::metric_rows(m, d);
    }
    if any_diag
        || any_damp
        || any_twist
        || !e.tendons.is_empty()
        || e.ca.is_some()
        || e.fluid.is_some()
        || !e.visc.is_empty()
    {
        e.diag = Some(vec![0.0; m.nv]);
    }
    if let Some(ec) = m.efm.as_ref().filter(|_| !m.flexes.is_empty()) {
        build_flexes(m, d, ec, &mut e);
    }
    d.efm = Some(Box::new(e));
}

/// The flexes' stiffness: assembled, and of those it leaves out the
/// operators (`flexMatrixFree`).
fn build_flexes(m: &Model, d: &Data, ec: &EfmConst, e: &mut Efm) {
    let out: Vec<bool> = (0..m.flexes.len()).map(|fi| asleep(m, d, fi)).collect();
    let p = &ec.pattern;
    let in_k = |fi: usize| p.has[fi] && !out[fi];
    e.general = p.general;
    if (0..m.flexes.len()).any(in_k) {
        e.k = efm_flex::assemble(m, d, p, &|fi| out[fi], awake_dofs(m, d).as_deref());
        if e.k.rownnz.iter().all(|n| *n == 0) {
            e.k = Csr::default();
        }
    }
    if !e.k.val.is_empty() {
        e.dofid = covered(m, |i| e.k.rownnz[i] > 0);
        e.chol_dof = e.dofid.clone();
        // `effCholApplies`.
        e.cholesky = !e.dofid.is_empty()
            && !ec.perm.is_empty()
            && (m.flexes.iter().zip(&p.has))
                .all(|(f, h)| !efm_flex::interp_processed(f) && (!h || efm_flex::mesh(f).dim < 3));
        e.edges = e.cholesky
            && factor_edges(m, d, ec, &e.dofid)
                .iter()
                .any(|a| !a.is_empty());
    }
    // (Standard flexes and cages first, then the volumes.)
    let (s1, s2) = scales(m);
    for volume in [false, true] {
        for (fi, f) in m.flexes.iter().enumerate() {
            let processed = efm_flex::interp_processed(f);
            if out[fi] || p.has[fi] || processed != volume || !(processed || efm_flex::active(f)) {
                continue;
            }
            let (a, b) = if volume { (-s1, -s2) } else { (s1, s2) };
            e.ops
                .extend(efm_flex::operator(m, d, fi, a, b).map(|op| (fi, op)));
        }
    }
    e.monolithic = m.opt.solver == SolverKind::CG && !m.opt.sleep && e.cholesky;
}

/// Each covered point's partners in the factor this step, ascending.
fn factor_edges(m: &Model, d: &Data, ec: &EfmConst, dofid: &[usize]) -> Vec<Vec<usize>> {
    let mut out = vec![std::collections::BTreeSet::new(); dofid.len()];
    for (fi, pairs) in ec.pairs.iter().enumerate() {
        if pairs.is_empty() || asleep(m, d, fi) {
            continue;
        }
        for &[a, b] in pairs {
            if let (Ok(a), Ok(b)) = (dofid.binary_search(&a), dofid.binary_search(&b)) {
                out[a].insert(b);
                out[b].insert(a);
            }
        }
    }
    out.into_iter().map(|s| s.into_iter().collect()).collect()
}

/// `effDiagStiff`: `ck`, `h` times each joint spring's stiffness where it
/// stands, not below zero; whether any is.
fn diag_stiff(m: &Model, d: &Data, e: &mut Efm) -> bool {
    e.ck = vec![0.0; m.nv];
    if !m.opt.spring {
        return false;
    }
    let h = m.opt.timestep;
    let awake = awake_dofs(m, d);
    let mut any = false;
    for (ji, j) in m.joints.iter().enumerate() {
        if (j.stiffness == 0.0 && j.stiffness_poly == [0.0; 2])
            || awake.as_ref().is_some_and(|a| !a[j.dofadr])
        {
            continue;
        }
        let stiff =
            |x: f64| super::forward::x_poly_force(j.stiffness, j.stiffness_poly, x, false).max(0.0);
        let (mut p, mut v) = (j.qposadr, j.dofadr);
        let mut rest = tendon::joint_spring(m, d, ji);
        if matches!(j.ty, JointType::Slide | JointType::Hinge) {
            let k = stiff(d.qpos[p] - rest[0]);
            e.ck[v] = h * k;
            any |= k > 0.0;
            continue;
        }
        // Isotropic: the spring's radial derivative on the three slides,
        // then, for small angles, on the three turns.
        if j.ty == JointType::Free {
            let k = stiff(norm(std::array::from_fn(|c| d.qpos[p + c] - rest[c])));
            e.ck[v..v + 3].fill(h * k);
            any |= k > 0.0;
            p += 3;
            v += 3;
            rest = &rest[3..];
        }
        let mut q: Q4 = std::array::from_fn(|c| d.qpos[p + c]);
        quat_normalize(&mut q);
        let k = stiff(norm(sub_quat(q, std::array::from_fn(|c| rest[c]))));
        e.ck[v..v + 3].fill(h * k);
        any |= k > 0.0;
    }
    any
}

/// The columns of an output row of actuator `i`'s moment (`moment_colind`).
fn moment_colind(m: &Model, d: &Data, i: usize, out: usize) -> Vec<usize> {
    let a = &m.actuators[i];
    match a.trn {
        Trn::Joint(j) | Trn::JointInParent(j) => {
            let j = &m.joints[j];
            (j.dofadr..j.dofadr + j.ty.nv()).collect()
        }
        Trn::So3Joint(j) => vec![m.joints[j].dofadr + out],
        Trn::Tendon(t) => super::derivative::tendon_j_colind(m, t),
        // (Compressed: the nonzeros.)
        _ => {
            let r = a.outadr + out;
            (0..m.nv)
                .filter(|&k| d.actuator_moment[r * m.nv + k] != 0.0)
                .collect()
        }
    }
}

/// The metric's last part, once the actuators' forces are known
/// (`mj_effActuation`): their gains' terms, clamped to the stabilizing sign,
/// and their shift of the smooth force; and the backbone's factor.
pub fn actuation(m: &Model, d: &mut Data) {
    let Some(mut e) = d.efm.take() else { return };
    let nv = m.nv;
    let h = m.opt.timestep;
    let awake = awake_dofs(m, d);
    e.nact = 0;
    e.rank1.clear();
    for &(t, ts) in &e.tendons {
        let cols = super::derivative::tendon_j_colind(m, t);
        if ts != 0.0 && !cols.is_empty() {
            let val = cols.iter().map(|&k| d.ten_j[t * nv + k]).collect();
            e.rank1.push(Rank1 {
                cols,
                val,
                scale: ts,
            });
        }
    }
    let nten = e.rank1.len();
    if let Some(ca) = &mut e.ca {
        ca.fill(0.0);
        for i in 0..m.actuators.len() {
            if !actuator_possible(m, i) || super::forward::actuator_deriv_skip(m, d, i) {
                continue;
            }
            let gv = (-super::forward::actuator_vel_deriv(m, d, i)).max(0.0);
            let gp = (-super::forward::actuator_len_deriv(m, d, i)).max(0.0);
            if gv == 0.0 && gp == 0.0 {
                continue;
            }
            e.nact += 1;
            let scale = h * h * gp + h * gv;
            let a = &m.actuators[i];
            for out in 0..a.outnum {
                let r = a.outadr + out;
                let cols = moment_colind(m, d, i, out);
                let val: Vec<f64> = cols
                    .iter()
                    .map(|&k| d.actuator_moment[r * nv + k])
                    .collect();
                if gp != 0.0 {
                    let ckv = h * gp * d.actuator_velocity[r];
                    for (&k, v) in cols.iter().zip(&val) {
                        ca[k] -= ckv * v;
                    }
                }
                if scale != 0.0 && !cols.is_empty() {
                    e.rank1.push(Rank1 { cols, val, scale });
                }
            }
        }
    }
    e.ncoupling = e.rank1.len();
    e.rank1.extend(e.twist.iter().cloned());
    if h > 0.0 {
        e.rank1.extend(e.visc.iter().map(|(c, cols, val)| Rank1 {
            cols: cols.clone(),
            val: val.clone(),
            scale: h * c,
        }));
    }
    e.chol = OnceLock::new();
    let nk = !e.k.val.is_empty();
    if e.diag.is_some() || nk {
        let mut qh = d.m.clone();
        if let Some(diag) = &e.diag {
            for i in 0..nv {
                qh[i * (nv + 1)] += diag[i];
            }
            for (n, r) in e.rank1.iter().enumerate() {
                for (&k, v) in r.cols.iter().zip(&r.val) {
                    if n < nten || awake.as_ref().is_none_or(|a| a[k]) {
                        qh[k * (nv + 1)] += r.scale * v * v;
                    }
                }
            }
            if let Some(f) = &e.fluid {
                for i in (0..nv).filter(|&i| awake.as_ref().is_none_or(|a| a[i])) {
                    for c in m.dof_ancestors[i].iter().copied().chain([i]) {
                        qh[i * nv + c] += f[i * nv + c];
                    }
                }
            }
            e.sdiag = Some(
                (0..nv)
                    .map(|i| {
                        if awake.as_ref().is_none_or(|a| a[i]) {
                            qh[i * (nv + 1)] - d.m[i * (nv + 1)]
                        } else {
                            0.0
                        }
                    })
                    .collect(),
            );
        }
        // A free point's own stiffness joins too.
        for &i in &e.dofid {
            if m.tree_dofnum[m.dof_treeid[i]] == 3 {
                for r in i..i + 3 {
                    let a = e.k.rowadr[r];
                    if let Some(p) = e.k.colind[a..a + e.k.rownnz[r]]
                        .iter()
                        .position(|&c| c == r)
                    {
                        qh[r * (nv + 1)] += e.k.val[a + p];
                    }
                }
            }
        }
        let mut inv = vec![0.0; nv];
        factor_ld(&mut qh, &mut inv, &m.dof_ancestors);
        e.qh = Some((qh, inv));
    }
    d.efm = Some(e);
}

/// `mj_effCanSkipQaccSmooth`: whether the solver options and the flexes let
/// `qacc_smooth` go unsolved — shared by [`skip_smooth`] and the IPC step's
/// deferred post-friction solve.
pub fn can_skip_qacc_smooth(m: &Model, d: &Data) -> bool {
    let o = &m.opt;
    if d.efm.is_none()
        || !matches!(o.solver, SolverKind::Newton | SolverKind::CG)
        || !o.warmstart
        || o.iterations == 0
        || (o.noslip_iterations > 0 && !o.primalnoslip)
    {
        return false;
    }
    // Conjugate gradients stall on a rod's bending without a warm smooth
    // acceleration, which its factor makes cheap.
    !(o.solver == SolverKind::CG
        && (0..m.flexes.len()).any(|fi| efm_flex::rod_active(&m.flexes[fi]) && !asleep(m, d, fi)))
}

/// `mj_effSkipQaccSmooth`: how much of `qacc_smooth` would be worked out
/// only to be left.
pub fn skip_smooth(m: &Model, d: &Data) -> Skip {
    let Some(e) = &d.efm else { return Skip::None };
    let coupled = m.flexes.iter().any(|f| f.possible())
        || (couplings(m)
            && ((0..m.tendons.len()).any(|t| tendon_possible(m, t))
                || (0..m.actuators.len()).any(|i| actuator_possible(m, i))));
    // (The IPC step solves many times over.)
    if !can_skip_qacc_smooth(m, d) || super::ipc::is_ipc(m) || d.efc_pos.is_empty() || !coupled {
        return Skip::None;
    }
    let awake = awake_dofs(m, d);
    let Some(isl) = super::island::find(m, d).filter(|_| !e.monolithic) else {
        return if awake.is_some() {
            Skip::None
        } else {
            Skip::All
        };
    };
    // The dofs no constraint reaches, though they may be in an island.
    let mut free = awake.unwrap_or_else(|| vec![true; m.nv]);
    for (dofs, rows) in isl.dofs.iter().zip(&isl.efcs) {
        for &i in dofs {
            free[i] = rows.is_empty();
        }
    }
    if !free.contains(&true) {
        return Skip::All;
    }
    // Only the backbone may act on them (`effSkipUnconstrainedOK`).
    if (0..m.nv).any(|i| free[i] && e.k.rownnz.get(i).is_some_and(|n| *n > 0))
        || e.ops
            .iter()
            .any(|(_, op)| op.dof().is_some_and(|i| free[i]))
        || e.rank1
            .iter()
            .any(|r| r.cols.len() > 1 && r.cols.iter().any(|&c| free[c]))
    {
        return Skip::None;
    }
    Skip::Constrained
}

/// `f + c + ca`, the metric's smooth force.
pub fn smooth_force(d: &Data) -> Vec<f64> {
    let e = d.efm.as_ref().unwrap();
    (0..d.qfrc_smooth.len())
        .map(|i| {
            let f = d.qfrc_smooth[i] + e.c[i];
            e.ca.as_ref().map_or(f, |ca| f + ca[i])
        })
        .collect()
}

/// `mj_effSolveUnconstrained`: the smooth acceleration of the dofs no
/// constraint reaches, by the backbone; zero on the others.
pub fn solve_unconstrained(m: &Model, d: &Data) -> Vec<f64> {
    let mut x = smooth_force(d);
    if let Some(isl) = super::island::find(m, d) {
        for (dofs, rows) in isl.dofs.iter().zip(&isl.efcs) {
            for &i in dofs.iter().filter(|_| !rows.is_empty()) {
                x[i] = 0.0;
            }
        }
    }
    backbone(d, &mut x);
    x
}

/// `x ← qH⁻¹·x`, or M's while the metric adds nothing to it.
pub fn backbone(d: &Data, x: &mut [f64]) {
    let (l, inv) = factor(d);
    solve_ld(l, inv, &d.m_rows, x);
}

/// The backbone's factor, or M's while the metric adds nothing to it
/// (`mj_effUseQH`).
pub fn factor(d: &Data) -> (&[f64], &[f64]) {
    match d.efm.as_ref().and_then(|e| e.qh.as_ref()) {
        Some((l, inv)) => (l, inv),
        None => (&d.qld, &d.qld_diaginv),
    }
}

/// `effAddRowTripleMul`: `res += scale·K·vec` over a point's three rows.
fn triple_mul(k: &Csr, i: usize, vec: &[f64], mut add: impl FnMut(usize, f64)) {
    let mut s = [0.0; 3];
    let ci = &k.colind[k.rowadr[i]..k.rowadr[i] + k.rownnz[i]];
    for (j, c) in ci.iter().enumerate().step_by(3) {
        let (x0, x1, x2) = (vec[*c], vec[c + 1], vec[c + 2]);
        for (r, s) in s.iter_mut().enumerate() {
            let v = &k.val[k.rowadr[i + r] + j..];
            *s += v[0] * x0 + v[1] * x1 + v[2] * x2;
        }
    }
    for (r, s) in s.into_iter().enumerate() {
        add(i + r, s);
    }
}

/// `mj_effMulAdd`: `res += (M̃ − M)·vec`; over an island,
/// `mj_effMulAddIsland`.
pub fn mul_add(d: &Data, res: &mut [f64], vec: &[f64]) {
    let Some(e) = &d.efm else { return };
    let nv = res.len();
    if let Some(diag) = &e.diag {
        for i in 0..nv {
            res[i] += diag[i] * vec[i];
        }
    }
    if let Some(f) = &e.fluid {
        for i in 0..nv {
            let x = vec[i];
            let mut acc = f[i * nv + i] * x;
            for &c in &d.m_rows[i] {
                acc += f[i * nv + c] * vec[c];
                res[c] += f[i * nv + c] * x;
            }
            res[i] += acc;
        }
    }
    mul_rank1(e, res, vec);
    if !e.general {
        for &i in &e.dofid {
            triple_mul(&e.k, i, vec, |r, s| res[r] += s);
        }
    } else {
        for (i, res) in res.iter_mut().enumerate().take(e.k.rownnz.len()) {
            let (a, n) = (e.k.rowadr[i], e.k.rownnz[i]);
            if n == 0 {
                continue;
            }
            let (val, ci) = (&e.k.val[a..a + n], &e.k.colind[a..a + n]);
            *res += if e.island {
                val.iter().zip(ci).fold(0.0, |s, (v, &c)| s + v * vec[c])
            } else {
                mj_dot_sparse(val, vec, ci)
            };
        }
    }
    if e.ops.is_empty() {
        return;
    }
    if e.island {
        let mut sum = vec![0.0; nv];
        for (_, op) in &e.ops {
            op.mul(&mut sum, vec);
        }
        for (r, s) in res.iter_mut().zip(sum) {
            *r += s;
        }
    } else {
        for (_, op) in &e.ops {
            op.mul(res, vec);
        }
    }
}

/// `effMulAddRank1`.
fn mul_rank1(e: &Efm, res: &mut [f64], vec: &[f64]) {
    for r in &e.rank1 {
        let mut dot = 0.0;
        for (&k, v) in r.cols.iter().zip(&r.val) {
            dot += v * vec[k];
        }
        dot *= r.scale;
        for (&k, v) in r.cols.iter().zip(&r.val) {
            res[k] += dot * v;
        }
    }
    // IPC's friction, summed where that is shorter (`effConKMulAdd`).
    if e.con.is_empty() {
        return;
    }
    if e.con_k.nnz >= e.con_k.raw {
        for r in e.con.iter().filter(|r| r.scale != 0.0) {
            let mut dot = 0.0;
            for (&k, v) in r.cols.iter().zip(&r.val) {
                dot += v * vec[k];
            }
            dot *= r.scale;
            for (&k, v) in r.cols.iter().zip(&r.val) {
                res[k] += dot * v;
            }
        }
        return;
    }
    for (i, row) in e.con_k.rows.iter().enumerate() {
        let Some((diag, off)) = row.split_last() else {
            continue;
        };
        let x = vec[i];
        let mut acc = diag.1 * x;
        for &(c, v) in off {
            acc += v * vec[c];
            res[c] += v * x;
        }
        res[i] += acc;
    }
}

/// `mj_effShift`: what depends on the velocity. `c = −h·∂²V/∂q²·qvel`, over
/// the flexes' `K` with its scale taken off, the joints' springs and the
/// tendons'; and the dampers' terms.
pub fn shift(m: &Model, d: &mut Data) {
    let Some(mut e) = d.efm.take() else { return };
    let h = m.opt.timestep;
    let nv = m.nv;
    let mut c = vec![0.0; nv];
    if let Some(ec) = m
        .efm
        .as_ref()
        .filter(|_| m.opt.spring && !m.flexes.is_empty())
    {
        shift_flex(m, d, ec, &e, &mut c);
        for fi in twisted(m, d) {
            for hi in 0..m.flexes[fi].rod[0] as usize {
                let Some((hk, [a, b])) = twist_hinge(m, fi, hi, h, 0.0) else {
                    continue;
                };
                let w = |i: Option<usize>| i.map_or(0.0, |i| d.qvel[i]);
                let ckv = hk * (w(b) - w(a));
                if let Some(b) = b {
                    c[b] -= ckv;
                }
                if let Some(a) = a {
                    c[a] += ckv;
                }
            }
        }
    }
    let awake = awake_dofs(m, d);
    if let Some(diag) = &mut e.diag {
        for i in (0..nv).filter(|&i| awake.as_ref().is_none_or(|a| a[i])) {
            let f = &m.dofs[i];
            let damp = if m.opt.damper {
                super::forward::x_poly_force(f.damping, f.damping_poly, d.qvel[i], true).max(0.0)
            } else {
                0.0
            };
            diag[i] = h * damp + h * e.ck[i];
            c[i] -= e.ck[i] * d.qvel[i];
        }
    }
    for (t, ts) in &mut e.tendons {
        let ten = &m.tendons[*t];
        let (mut k, mut b) = (0.0, 0.0);
        let cable = tendon::cable(m, d, *t);
        if let Some(cable) = &cable {
            (k, b) = (cable.dtdx.max(0.0), cable.dtdv.max(0.0));
        }
        if m.opt.spring && cable.is_none() {
            let x = tendon::stretch(d.ten_length[*t], tendon::length_spring(m, d, *t));
            if x != 0.0 {
                k = super::forward::x_poly_force(ten.stiffness, ten.stiffness_poly, x, false)
                    .max(0.0);
            }
        }
        if m.opt.damper && cable.is_none() {
            b = super::forward::x_poly_force(
                ten.damping,
                ten.damping_poly,
                d.ten_velocity[*t],
                true,
            )
            .max(0.0);
        }
        *ts = h * h * k + h * b;
        if k != 0.0 {
            let ckv = h * k * d.ten_velocity[*t];
            for i in super::derivative::tendon_j_colind(m, *t) {
                c[i] -= ckv * d.ten_j[*t * nv + i];
            }
        }
    }
    if let Some(f) = &mut e.fluid {
        let mut q = vec![0.0; nv * nv];
        super::forward::fluid_derivative(m, d, &mut q, true);
        for i in 0..nv {
            for k in m.dof_ancestors[i].iter().copied().chain([i]) {
                f[i * nv + k] = q[i * nv + k] * -h;
            }
        }
    }
    e.c = c;
    d.efm = Some(e);
}

/// The flexes' part, `c −= h·K·qvel`: by the assembled `K` with its scale
/// taken off (`effShiftFlexCSR`), by the operators for the others.
fn shift_flex(m: &Model, d: &Data, ec: &EfmConst, e: &Efm, c: &mut [f64]) {
    let h = m.opt.timestep;
    let (s1, s2) = scales(m);
    let nf = m.flexes.len();
    let held: Vec<usize> = (0..nf)
        .filter(|&fi| ec.pattern.has[fi] && !asleep(m, d, fi))
        .collect();
    let awake = |fi: usize| !m.flexes[fi].rigid && !asleep(m, d, fi);
    let op = |fi: usize, s: f64| efm_flex::operator(m, d, fi, s, 0.0);
    // Each point's scale, unless a rod is there, whose damping is not a
    // multiple of its stiffness, or a point has two.
    let mut damp: Vec<Option<f64>> = vec![None; m.nv];
    let uniform = held
        .windows(2)
        .all(|w| damping(&m.flexes[w[0]]) == damping(&m.flexes[w[1]]));
    let mut csr = !e.dofid.is_empty()
        && !e.general
        && !held.is_empty()
        && !held.iter().any(|&fi| efm_flex::rod_active(&m.flexes[fi]));
    let mixed = csr && !uniform;
    for &fi in held.iter().filter(|_| mixed) {
        let f = &m.flexes[fi];
        for &b in efm_flex::mesh(f).bodies {
            let b = &m.bodies[m.bodies[b].weldid];
            if b.dofnum == 3 {
                csr &= damp[b.dofadr].is_none_or(|x| x == damping(f));
                damp[b.dofadr] = Some(damping(f));
            }
        }
    }
    if csr {
        for &i in &e.dofid {
            let df = if uniform {
                Some(damping(&m.flexes[held[0]]))
            } else {
                damp[i]
            };
            let Some(df) = df else { continue };
            let sc = -h / (s1 + s2 * df);
            triple_mul(&e.k, i, &d.qvel, |r, x| c[r] += sc * x);
        }
        for fi in (0..nf).filter(|&fi| awake(fi) && !ec.pattern.has[fi]) {
            let s = if efm_flex::interp_processed(&m.flexes[fi]) {
                h
            } else {
                -h
            };
            if let Some(op) = op(fi, s) {
                op.mul(c, &d.qvel);
            }
        }
        return;
    }
    let volume = |fi: &usize| efm_flex::interp_processed(&m.flexes[*fi]);
    for fi in (0..nf).filter(|&fi| awake(fi)).filter(volume) {
        if let Some(op) = op(fi, h) {
            op.mul(c, &d.qvel);
        }
    }
    let ops: Vec<Op> = (0..nf)
        .filter(|&fi| awake(fi) && !volume(&fi))
        .filter_map(|fi| op(fi, -h))
        .collect();
    if (0..nf).any(|fi| !m.flexes[fi].rigid && !awake(fi)) {
        ops.iter().for_each(|op| op.mul(c, &d.qvel));
    } else {
        ops.iter().for_each(|op| op.mul_bend(c, &d.qvel));
        ops.iter().for_each(|op| op.mul_stretch(c, &d.qvel));
    }
}

/// The lower triangle by rows of what the metric adds to M, or with `add_m`
/// of the metric itself (`mj_effLower`). Sums run in MuJoCo's order, which
/// differs when some term couples several dofs.
pub fn lower(d: &Data, add_m: bool) -> Vec<Vec<(usize, f64)>> {
    let nv = d.qacc.len();
    let e = d.efm.as_ref().unwrap();
    let mut d1 = vec![0.0; nv];
    // Each dof's terms of several dofs, and its value there scaled.
    let mut by_col: Vec<Vec<(usize, f64)>> = vec![Vec::new(); nv];
    let mut multi = false;
    for (n, r) in e.rank1.iter().enumerate() {
        if let ([c], [v]) = (&r.cols[..], &r.val[..]) {
            d1[*c] += (r.scale * v) * v;
            continue;
        }
        multi = true;
        for (&c, v) in r.cols.iter().zip(&r.val) {
            by_col[c].push((n, r.scale * v));
        }
    }
    let mut out = Vec::with_capacity(nv);
    for i in 0..nv {
        let mut diag = e.diag.as_ref().map_or(0.0, |x| x[i]) + d1[i];
        let k: Vec<(usize, f64)> = e.k.rownnz.get(i).map_or(Vec::new(), |&n| {
            let a = e.k.rowadr[i];
            (a..a + n)
                .map(|p| (e.k.colind[p], e.k.val[p]))
                .take_while(|x| x.0 <= i)
                .collect()
        });
        // M and the fluid share a pattern.
        let g: Vec<(usize, f64)> = if add_m || e.fluid.is_some() {
            d.m_rows[i]
                .iter()
                .copied()
                .chain([i])
                .map(|c| (c, if add_m { d.m[i * nv + c] } else { 0.0 }))
                .collect()
        } else {
            Vec::new()
        };
        let drag = |c: usize| e.fluid.as_ref().map_or(0.0, |f| f[i * nv + c]);
        let rub: &[(usize, f64)] = e.con_k.rows.get(i).map_or(&[], |r| r);
        let mut row: Vec<(usize, f64)> = Vec::new();
        if !multi {
            // A sorted merge.
            let (mut a, mut b, mut r) = (0, 0, 0);
            while a < k.len() || b < g.len() || r < rub.len() {
                let (ca, cb) = (k.get(a).map_or(nv, |x| x.0), g.get(b).map_or(nv, |x| x.0));
                let cr = rub.get(r).map_or(nv, |x| x.0);
                let col = ca.min(cb).min(cr);
                let mut val = 0.0;
                if ca == col {
                    val += k[a].1;
                    a += 1;
                }
                if cb == col {
                    val += g[b].1;
                    val += drag(col);
                    b += 1;
                }
                if cr == col {
                    val += rub[r].1;
                    r += 1;
                }
                if col < i {
                    row.push((col, val));
                } else {
                    diag += val;
                    break;
                }
            }
        } else {
            let mut add = |row: &mut Vec<(usize, f64)>, c: usize, v: f64| {
                if c == i {
                    diag += v;
                } else if c < i {
                    match row.iter_mut().find(|x| x.0 == c) {
                        Some(x) => x.1 += v,
                        None => row.push((c, v)),
                    }
                }
            };
            for &(c, v) in &k {
                add(&mut row, c, v);
            }
            for &(c, v) in &g {
                add(&mut row, c, v + drag(c));
            }
            for &(c, v) in rub {
                add(&mut row, c, v);
            }
            for &(n, s) in &by_col[i] {
                for (&c, v) in e.rank1[n].cols.iter().zip(&e.rank1[n].val) {
                    add(&mut row, c, s * v);
                }
            }
            row.sort_by_key(|x| x.0);
        }
        if diag != 0.0 || add_m {
            row.push((i, diag));
        }
        out.push(row);
    }
    out
}

/// `effSolveNewton`: `M̃·x = b` by Cholesky, dense or sparse as the solver's
/// Hessian is.
fn solve_newton(d: &Data, b: &[f64]) -> Vec<f64> {
    let nv = b.len();
    let h = lower(d, true);
    if d.jac_sparse {
        let pattern: Vec<Vec<usize>> = h.iter().map(|r| r.iter().map(|x| x.0).collect()).collect();
        let mut f = sparse::Factor::symbolic(&sparse::upper_of(&pattern));
        f.numeric(&h, MINVAL);
        return f.solve(&f.l, b);
    }
    let mut l = vec![0.0; nv * nv];
    for (i, row) in h.iter().enumerate() {
        for &(c, v) in row {
            l[i * nv + c] = v;
        }
    }
    chol_factor(&mut l, nv, MINVAL);
    chol_solve(&l, b, nv)
}

/// Whether a free body can take its gyroscopic term on its own
/// (`mjd_freeGyroJoints`): no constraint reaches it, nor any term of the
/// metric that couples it to others; by body.
fn gyro_bodies(m: &Model, d: &Data, e: &Efm) -> Vec<usize> {
    let nv = m.nv;
    let mut tied = vec![false; m.tree_dofadr.len()];
    for f in m.flexes.iter().filter(|f| f.possible()) {
        for &b in if f.order > 0 {
            &f.nodebody
        } else {
            &f.vertbody
        } {
            if let Some(t) = m.body_treeid[b] {
                tied[t] = true;
            }
        }
    }
    for r in e
        .rank1
        .iter()
        .chain(e.con.iter().filter(|r| r.scale != 0.0))
    {
        for &c in &r.cols {
            tied[m.dof_treeid[c]] = true;
        }
    }
    for i in 0..nv {
        tied[m.dof_treeid[i]] |= e.k.rownnz.get(i).is_some_and(|n| *n > 0);
    }
    if d.efc_cols.is_empty() {
        for (i, v) in d.efc_j.iter().enumerate() {
            if *v != 0.0 {
                tied[m.dof_treeid[i % nv]] = true;
            }
        }
    } else {
        for &c in d.efc_cols.iter().flatten() {
            tied[m.dof_treeid[c]] = true;
        }
    }
    (1..m.bodies.len())
        .filter(|&b| {
            super::derivative::is_free_body(m, b) && {
                let t = m.dof_treeid[m.bodies[b].dofadr];
                !tied[t] && d.tree_awake[t]
            }
        })
        .collect()
}

/// Each such body's first dof and its 6×6 block of the metric, unsymmetric
/// with the gyroscopic derivative in it (`mjd_freeMhat`).
pub fn gyro_blocks(m: &Model, d: &Data) -> Vec<(usize, [f64; 36])> {
    let Some(e) = &d.efm else { return Vec::new() };
    gyro_bodies(m, d, e)
        .into_iter()
        .map(|b| {
            let adr = m.bodies[b].dofadr;
            let mut a = super::derivative::free_m(m, d, adr);
            if let Some(diag) = &e.diag {
                for r in 0..6 {
                    a[7 * r] += diag[adr + r];
                }
            }
            if let Some(f) = &e.fluid {
                for r in 0..6 {
                    for &c in &m.dof_ancestors[adr + r] {
                        a[6 * r + c - adr] += f[(adr + r) * m.nv + c];
                        a[6 * (c - adr) + r] += f[(adr + r) * m.nv + c];
                    }
                    a[7 * r] += f[(adr + r) * (m.nv + 1)];
                }
            }
            super::derivative::add_free_bias(m, d, b, m.opt.timestep, &mut a);
            (adr, a)
        })
        .collect()
}

/// `discreteGyro`: those bodies' accelerations again, with it.
pub fn gyro(m: &Model, d: &mut Data) {
    let blocks = gyro_blocks(m, d);
    if blocks.is_empty() {
        return;
    }
    let f = smooth_force(d);
    for (adr, a) in blocks {
        if let Some(x) = super::derivative::solve_lu6(a, &f[adr..adr + 6]) {
            d.qacc[adr..adr + 6].copy_from_slice(&x);
        }
    }
}

/// The preconditioner of a primal solve (`effBlockApply`,
/// `mj_effPrecIsland`): of the points `K` covers, under conjugate gradients
/// the inverse of the diagonal of `M + K + JᵀDJ`, over every row, active or
/// not (`mj_effPrecFold`), under Newton the sparse factor; of the rest the
/// trees constraints touch, the rods' twist angles, and the backbone.
#[derive(Debug, Clone, Default)]
pub struct Prec {
    /// The folded diagonal, if there is one.
    fold: Option<Vec<f64>>,
    /// Trees' factored blocks, each with its first dof and its size.
    trees: Vec<(usize, usize, Vec<f64>)>,
    chol: Option<Arc<Chol>>,
}

impl Prec {
    pub fn new(m: &Model, d: &Data, newton: bool) -> Prec {
        let Some(e) = &d.efm else {
            return Prec::default();
        };
        if newton {
            return Prec {
                chol: chol(m, d),
                ..Default::default()
            };
        }
        if e.dofid.is_empty() && e.chains.is_empty() {
            return Prec::default();
        }
        let nv = d.qacc.len();
        let mut l = vec![0.0; nv];
        for (l, row) in l.iter_mut().zip(&e.con_k.rows) {
            *l += row.last().map_or(0.0, |x| x.1);
        }
        for (r, &dd) in d.efc_d.iter().enumerate() {
            let j = &d.efc_j[r * nv..(r + 1) * nv];
            for c in 0..nv {
                if j[c] != 0.0 {
                    l[c] += dd * j[c] * j[c];
                }
            }
        }
        let touched: Vec<bool> = l.iter().map(|x| *x > 0.0).collect();
        for &i in &e.dofid {
            for r in i..i + 3 {
                let diag = d.m[r * nv + r] + e.sdiag.as_ref().map_or(0.0, |s| s[r]) + l[r];
                l[r] = 1.0 / (diag + e.k_diag(r)).max(MINVAL);
            }
        }
        let trees = if e.dofid.is_empty() {
            Vec::new()
        } else {
            tree_blocks(m, d, e, &touched)
        };
        Prec {
            fold: Some(l),
            trees,
            chol: None,
        }
    }

    pub fn apply(&self, d: &Data, b: &[f64]) -> Vec<f64> {
        let mut x = b.to_vec();
        let Some(e) = &d.efm else {
            backbone(d, &mut x);
            return x;
        };
        let fold = self.fold.as_ref().filter(|_| !e.dofid.is_empty());
        if 3 * e.dofid.len() == b.len() {
            if let Some(l) = fold {
                return b.iter().zip(l).map(|(b, l)| b * l).collect();
            }
            if let Some(c) = &self.chol {
                c.solve(&e.chol_dof, b, &mut x);
                return x;
            }
        }
        if fold.is_some() || self.chol.is_some() {
            for &i in &e.dofid {
                x[i..i + 3].fill(0.0);
            }
            for (i, n, _) in &self.trees {
                x[*i..i + n].fill(0.0);
            }
        }
        backbone(d, &mut x);
        e.twist_solve(d, self.fold.as_deref(), b, &mut x);
        if let Some(l) = fold {
            for &i in &e.dofid {
                for r in i..i + 3 {
                    x[r] = b[r] * l[r];
                }
            }
            for (i, n, l) in &self.trees {
                x[*i..i + n].copy_from_slice(&chol_solve(l, &b[*i..i + n], *n));
            }
        } else if let Some(c) = &self.chol {
            c.solve(&e.chol_dof, b, &mut x);
        }
        x
    }
}

/// `effPrecFoldTreeBlocks`: the trees off the covered points that some
/// constraint touches, as dense blocks of `M̃ + JᵀDJ`, factored.
fn tree_blocks(m: &Model, d: &Data, e: &Efm, touched: &[bool]) -> Vec<(usize, usize, Vec<f64>)> {
    const MAX: usize = 36;
    const CAP: usize = 16384;
    let nv = d.qacc.len();
    let global: Vec<usize> = match &d.islands {
        Some(isl) if nv < m.nv => isl.dofs[0].clone(),
        _ => (0..nv).collect(),
    };
    let mut covered = vec![false; nv];
    for &i in &e.dofid {
        covered[i..i + 3].fill(true);
    }
    let filter = super::sleep::filtering(m, d);
    // The trees in scope: first dof here and size.
    let mut trees = Vec::new();
    let mut i = 0;
    while i < nv {
        let t = m.dof_treeid[global[i]];
        let n = m.tree_dofnum[t];
        if n <= MAX && (!filter || d.tree_awake[t]) && !covered[i..i + n].contains(&true) {
            trees.push((i, n));
        }
        i += n;
    }
    let mut cap = 0;
    for (_, n) in &trees {
        if cap + 2 + n * n <= CAP {
            cap += 2 + n * n;
        }
    }
    let chained = |i: usize| e.sdiag.is_some() && e.chains.iter().any(|c| c.dofs.contains(&i));
    let mut used = 0;
    let mut blk = vec![usize::MAX; nv];
    let mut out: Vec<(usize, usize, Vec<f64>)> = Vec::new();
    for (i, n) in trees {
        if !touched[i..i + n].contains(&true) || (n == 1 && chained(i)) || used + 2 + n * n > cap {
            continue;
        }
        if out.len() >= cap / 3 {
            break;
        }
        used += 2 + n * n;
        blk[i..i + n].fill(out.len());
        let mut b = vec![0.0; n * n];
        for r in 0..n {
            let g = i + r;
            for c in d.m_rows[g].iter().copied().chain([g]) {
                b[r * n + c - i] +=
                    d.m[g * nv + c] + e.fluid.as_ref().map_or(0.0, |f| f[g * nv + c]);
            }
            if let Some(diag) = &e.diag {
                b[r * n + r] += diag[g];
            }
        }
        for r in (0..n).filter(|_| !e.k.val.is_empty()) {
            let (a, nnz) = (e.k.rowadr[i + r], e.k.rownnz[i + r]);
            for p in a..a + nnz {
                let c = e.k.colind[p];
                if c > i + r {
                    break;
                }
                if c >= i {
                    b[r * n + c - i] += e.k.val[p];
                }
            }
        }
        for r in 0..n {
            for &(c, v) in e
                .con_k
                .rows
                .get(i + r)
                .into_iter()
                .flatten()
                .filter(|x| x.0 >= i)
            {
                b[r * n + c - i] += v;
            }
        }
        out.push((i, n, b));
    }
    // `effAccumRowToBlocks`.
    let add_row =
        |out: &mut [(usize, usize, Vec<f64>)], cols: &[usize], val: &[f64], scale: f64| {
            for (a, &ca) in cols.iter().enumerate() {
                let Some((i, n, b)) = out.get_mut(blk[ca]) else {
                    continue;
                };
                let sva = scale * val[a];
                for (&cb, vb) in cols[..=a].iter().zip(val) {
                    if blk[cb] == blk[ca] {
                        b[(ca.max(cb) - *i) * *n + ca.min(cb) - *i] += sva * vb;
                    }
                }
            }
        };
    for r in &e.rank1 {
        add_row(&mut out, &r.cols, &r.val, r.scale);
    }
    for (r, &dd) in d.efc_d.iter().enumerate().filter(|x| *x.1 > 0.0) {
        let j = &d.efc_j[r * nv..(r + 1) * nv];
        if let Some(cols) = d.efc_cols.get(r) {
            let val: Vec<f64> = cols.iter().map(|&c| j[c]).collect();
            add_row(&mut out, cols, &val, dd);
            continue;
        }
        for (i, n, b) in &mut out {
            let jb = &j[*i..*i + *n];
            for r in (0..*n).filter(|&r| jb[r] != 0.0) {
                let dji = dd * jb[r];
                for c in 0..=r {
                    b[r * *n + c] += dji * jb[c];
                }
            }
        }
    }
    out.retain_mut(|(_, n, b)| chol_factor(b, *n, MINVAL) == *n);
    out
}

impl Efm {
    /// IPC's friction for the rest of the step.
    pub fn set_contacts(&mut self, nv: usize, rows: Vec<Rank1>) {
        self.con_k = if rows.is_empty() {
            ConK::default()
        } else {
            ConK::new(nv, &rows)
        };
        self.con = rows;
    }

    /// `K`'s diagonal.
    fn k_diag(&self, i: usize) -> f64 {
        let a = self.k.rowadr[i];
        let p = self.k.colind[a..a + self.k.rownnz[i]].binary_search(&i);
        p.map_or(0.0, |p| self.k.val[a + p])
    }

    /// `effTwistSolve`: the twist angles of each rod in place of the
    /// backbone's, by the factor of their tridiagonal block; `extra` joins
    /// its diagonal.
    fn twist_solve(&self, d: &Data, extra: Option<&[f64]>, rhs: &[f64], x: &mut [f64]) {
        let nv = rhs.len();
        let Some(sdiag) = &self.sdiag else { return };
        for ch in &self.chains {
            let n = ch.dofs.len();
            let mut z: Vec<f64> = ch.dofs.iter().map(|&i| rhs[i]).collect();
            let mut diag: Vec<f64> = (ch.dofs.iter())
                .map(|&i| (d.m[i * nv + i] + sdiag[i] + extra.map_or(0.0, |l| l[i])).max(MINVAL))
                .collect();
            let mut off = ch.off.clone();
            for k in 0..n - 1 {
                let lk = off[k] / diag[k];
                off[k] = lk;
                diag[k + 1] = (diag[k + 1] - lk * lk * diag[k]).max(MINVAL);
                z[k + 1] -= lk * z[k];
            }
            z[n - 1] /= diag[n - 1];
            for k in (0..n - 1).rev() {
                z[k] = z[k] / diag[k] - off[k] * z[k + 1];
            }
            for (&i, z) in ch.dofs.iter().zip(z) {
                x[i] = z;
            }
        }
    }
}

/// The step's sparse factor, worked out once (`effCholReady`).
fn chol(m: &Model, d: &Data) -> Option<Arc<Chol>> {
    let e = d.efm.as_ref()?;
    e.chol
        .get_or_init(|| {
            if e.cholesky {
                Chol::new(m, d, e).map(Arc::new)
            } else {
                None
            }
        })
        .clone()
}

/// Have it ready, if the solver's islands will ask for it.
pub fn ensure_chol(m: &Model, d: &Data) {
    let _ = chol(m, d);
}

/// `mj_effCGMonolithic` as the solver asks it, when a factor tried for the
/// smooth acceleration may have failed.
pub fn monolithic(d: &Data) -> bool {
    d.efm
        .as_ref()
        .is_some_and(|e| e.monolithic && (e.skip != Skip::None || e.edges))
}

/// The metric over an island's dofs alone, `local[dof]` their places in it.
pub fn restrict(e: &Efm, dofs: &[usize], local: &[usize]) -> Efm {
    let mut k = Csr::default();
    for &i in dofs.iter().filter(|_| !e.k.val.is_empty()) {
        let (a, n) = (e.k.rowadr[i], e.k.rownnz[i]);
        k.rowadr.push(k.val.len());
        k.rownnz.push(n);
        k.colind
            .extend(e.k.colind[a..a + n].iter().map(|&c| local[c]));
        k.val.extend(&e.k.val[a..a + n]);
    }
    let pick = |v: &Vec<f64>| dofs.iter().map(|&i| v[i]).collect::<Vec<f64>>();
    let nv = e.c.len();
    let square = |l: &Vec<f64>| {
        dofs.iter()
            .flat_map(|&i| dofs.iter().map(move |&j| l[i * nv + j]))
            .collect::<Vec<f64>>()
    };
    // (A term's trees all share an island, and so do a flex's.)
    let terms = |r: &[Rank1]| -> Vec<Rank1> {
        (r.iter().filter(|r| local[r.cols[0]] != usize::MAX))
            .map(|r| Rank1 {
                cols: r.cols.iter().map(|&c| local[c]).collect(),
                ..r.clone()
            })
            .collect()
    };
    let mut ops: Vec<(usize, Op)> = e
        .ops
        .iter()
        .filter_map(|(fi, op)| op.restrict(local).map(|op| (*fi, op)))
        .collect();
    ops.sort_by_key(|x| x.0);
    Efm {
        c: pick(&e.c),
        ca: e.ca.as_ref().map(pick),
        ck: Vec::new(),
        diag: e.diag.as_ref().map(pick),
        sdiag: e.sdiag.as_ref().map(pick),
        tendons: Vec::new(),
        nact: e.nact,
        rank1: terms(&e.rank1),
        ncoupling: 0,
        twist: Vec::new(),
        con: Vec::new(),
        con_k: ConK::default(),
        visc: (e.visc.iter().filter(|r| local[r.1[0]] != usize::MAX))
            .map(|(c, cols, val)| (*c, cols.iter().map(|&k| local[k]).collect(), val.clone()))
            .collect(),
        chains: (e.chains.iter().filter(|c| local[c.dofs[0]] != usize::MAX))
            .map(|c| Chain {
                dofs: c.dofs.iter().map(|&i| local[i]).collect(),
                off: c.off.clone(),
            })
            .collect(),
        fluid: e.fluid.as_ref().map(square),
        qh: e.qh.as_ref().map(|(l, inv)| (square(l), pick(inv))),
        k,
        general: e.general,
        // One island of every dof is multiplied as the whole.
        island: dofs.len() < nv || !e.ops.is_empty(),
        ops,
        dofid: e
            .dofid
            .iter()
            .map(|&i| local[i])
            .filter(|&i| i != usize::MAX)
            .collect(),
        cholesky: e.cholesky,
        edges: e.edges,
        chol: e.chol.clone(),
        chol_dof: e.chol_dof.iter().map(|&i| local[i]).collect(),
        monolithic: e.monolithic,
        skip: e.skip,
    }
}

/// `M̃·x = b` (`mj_effSolve`): by the backbone where it is the whole
/// metric; under Newton by Cholesky; else by conjugate gradients,
/// preconditioned by the sparse factor of the rods' and cloths' blocks, by
/// symmetric Gauss-Seidel sweeps, or by the backbone.
pub fn solve(m: &Model, d: &Data, b: &[f64]) -> Vec<f64> {
    let nv = m.nv;
    let mut prec = Prec::default();
    let Some(e) = &d.efm else {
        return prec.apply(d, b);
    };
    let flexes = (0..m.flexes.len()).any(|fi| m.flexes[fi].possible() && !asleep(m, d, fi));
    if e.tendons.is_empty() && e.nact == 0 && !flexes && e.con.is_empty() && e.visc.is_empty() {
        return prec.apply(d, b);
    }
    let mut x = vec![0.0; nv];
    let bn = mj_dot(b, b, nv);
    if bn <= MINVAL {
        return x;
    }
    let tolerance = m.opt.tolerance.max(1e-15);
    let tol = tolerance * tolerance * bn;
    if m.opt.solver == SolverKind::Newton && e.ops.is_empty() {
        // The factor will do if it has the whole metric (`effCholCoversMetric`).
        let mut held = vec![false; nv];
        for &i in &e.dofid {
            held[i..i + 3].fill(true);
        }
        // Under IPC the factor is reserved before the friction rows join
        // the metric, so with any it does not cover them.
        let covers = m.opt.iterations > 0
            && !(!e.con.is_empty() && super::ipc::is_ipc(m))
            && e.cholesky
            && !e.general
            && e.dofid.iter().all(|&i| m.tree_dofnum[m.dof_treeid[i]] == 3)
            && e.rank1[..e.ncoupling].iter().all(|r| r.cols.len() <= 1)
            // (Nor the SPH rows.)
            && e.visc.is_empty()
            && e.con.iter().filter(|r| r.scale > 0.0).all(|r| r.cols.iter().all(|&c| held[c]));
        if !covers || chol(m, d).is_none() {
            return solve_newton(d, b);
        }
    }
    prec.chol = chol(m, d);
    if prec.chol.is_none() && !e.k.val.is_empty() && solve_sgs(m, d, &mut x, b, bn, tol) {
        return x;
    }
    let mut r = b.to_vec();
    let mut z = prec.apply(d, &r);
    let mut p = z.clone();
    let mut rz = mj_dot(&r, &z, nv);
    for _ in 0..m.opt.iterations {
        let mut ap = super::smooth::mul_sym(&d.m, &d.m_rows, &p);
        mul_add(d, &mut ap, &p);
        let pap = mj_dot(&p, &ap, nv);
        if pap <= 0.0 {
            break;
        }
        let alpha = rz / pap;
        for i in 0..nv {
            x[i] += p[i] * alpha;
            r[i] += ap[i] * -alpha;
        }
        if mj_dot(&r, &r, nv) < tol {
            break;
        }
        z = prec.apply(d, &r);
        let rznew = mj_dot(&r, &z, nv);
        if rznew <= 0.0 {
            break;
        }
        let beta = rznew / rz;
        for i in 0..nv {
            p[i] = z[i] + p[i] * beta;
        }
        rz = rznew;
    }
    x
}

/// A point's three rows of `K` for the Gauss-Seidel sweeps: its first dof,
/// the rows, their columns, and where its own block is.
struct Triple<'a> {
    i: usize,
    v: [&'a [f64]; 3],
    ci: &'a [usize],
    pos: usize,
}

impl Triple<'_> {
    /// `Σ K·u` over the blocks at `at`, in their order.
    fn sum(&self, at: impl Iterator<Item = usize>, u: &[f64]) -> [f64; 3] {
        let mut s = [0.0; 3];
        for j in at {
            let c = self.ci[j];
            for r in 0..3 {
                s[r] +=
                    self.v[r][j] * u[c] + self.v[r][j + 1] * u[c + 1] + self.v[r][j + 2] * u[c + 2];
            }
        }
        s
    }
}

/// `effSolveSGS`: conjugate gradients split by the sweeps of symmetric
/// Gauss-Seidel over the covered points, and by the backbone's factor over
/// the other dofs, by Eisenstat's trick; the terms coupling the two are
/// applied outside the split. False where it does not apply.
fn solve_sgs(m: &Model, d: &Data, x: &mut [f64], b: &[f64], bn: f64, tol: f64) -> bool {
    let nv = m.nv;
    let e = d.efm.as_ref().unwrap();
    let k = &e.k;
    let drag = |i: usize, c: usize| e.fluid.as_ref().map_or(0.0, |f| f[i * nv + c]);
    if e.dofid.is_empty()
        || e.general
        || e.dofid.iter().any(|&i| {
            m.tree_dofnum[m.dof_treeid[i]] != 3
                || (i..i + 3).any(|r| {
                    d.m_rows[r]
                        .iter()
                        .any(|&c| d.m[r * nv + c] != 0.0 || drag(r, c) != 0.0)
                })
        })
    {
        return false;
    }
    let mut free = vec![true; nv];
    for &i in &e.dofid {
        free[i..i + 3].fill(false);
    }
    let free: Vec<usize> = (0..nv).filter(|&i| free[i]).collect();
    let (qh, qh_inv) = e.qh.as_ref().unwrap();
    let diag_of = |i: usize| e.diag.as_ref().map_or(0.0, |x| x[i]);
    let rows: Vec<Triple> = e
        .dofid
        .iter()
        .map(|&i| {
            let n = k.rownnz[i];
            let ci = &k.colind[k.rowadr[i]..k.rowadr[i] + n];
            Triple {
                i,
                v: std::array::from_fn(|r| &k.val[k.rowadr[i + r]..k.rowadr[i + r] + n]),
                ci,
                pos: ci.iter().position(|&c| c == i).unwrap(),
            }
        })
        .collect();
    let (mut dd, mut inv, mut dsub) = (vec![0.0; nv], vec![0.0; nv], vec![0.0; nv]);
    for t in &rows {
        for r in 0..3 {
            let i = t.i + r;
            let df = diag_of(i) + drag(i, i);
            let d0 = d.m[i * nv + i] + df + t.v[r][t.pos + r];
            let extra = e.sdiag.as_ref().map_or(0.0, |s| (s[i] - df).max(0.0));
            dd[i] = (d0 + extra).max(MINVAL);
            inv[i] = 1.0 / dd[i];
            dsub[i] = 2.0 * dd[i] - d0;
        }
    }
    for &i in &free {
        inv[i] = qh_inv[i].max(MINVAL);
        dd[i] = 1.0 / inv[i];
    }
    // `(D + L)⁻¹·rhs`; off the points, half the backbone's solve
    // (`effUncovFwd`).
    let forward = |rhs: &[f64]| {
        let mut u = vec![0.0; nv];
        for t in &rows {
            let (i, p, v) = (t.i, t.pos, &t.v);
            let s = t.sum((0..p).step_by(3), &u);
            u[i] = (rhs[i] - s[0]) * inv[i];
            u[i + 1] = (rhs[i + 1] - s[1] - v[1][p] * u[i]) * inv[i + 1];
            u[i + 2] = (rhs[i + 2] - s[2] - v[2][p] * u[i] - v[2][p + 1] * u[i + 1]) * inv[i + 2];
        }
        for &i in &free {
            u[i] = rhs[i];
        }
        for &i in free.iter().rev() {
            let vi = u[i];
            for &c in d.m_rows[i].iter().filter(|_| vi != 0.0) {
                u[c] -= qh[i * nv + c] * vi;
            }
        }
        for &i in &free {
            u[i] *= inv[i];
        }
        u
    };
    let mut rt = forward(b);
    let (mut p, mut rho) = (vec![0.0; nv], 0.0);
    for i in 0..nv {
        p[i] = dd[i] * rt[i];
        rho += rt[i] * p[i];
    }
    let mut ratio = if rho > 0.0 { bn / rho } else { 1.0 };
    let mut rho_check = rho;
    let (mut t, mut w) = (vec![0.0; nv], vec![0.0; nv]);
    for it in 0..m.opt.iterations {
        // `t = (D + Lᵀ)⁻¹·p`, `w = p − (2D − D₀)·t`.
        for q in rows.iter().rev() {
            let (i, o, v) = (q.i, q.pos, &q.v);
            let s = q.sum((o + 3..q.ci.len()).step_by(3).rev(), &t);
            t[i + 2] = (p[i + 2] - s[2]) * inv[i + 2];
            t[i + 1] = (p[i + 1] - s[1] - v[1][o + 2] * t[i + 2]) * inv[i + 1];
            t[i] = (p[i] - s[0] - v[0][o + 1] * t[i + 1] - v[0][o + 2] * t[i + 2]) * inv[i];
            for r in i..i + 3 {
                w[r] = p[r] - dsub[r] * t[r];
            }
        }
        for &i in &free {
            w[i] = 0.0;
            let mut ti = p[i] * inv[i];
            for &c in &d.m_rows[i] {
                ti -= qh[i * nv + c] * t[c];
            }
            t[i] = ti;
        }
        mul_rank1(e, &mut w, &t);
        for (_, op) in &e.ops {
            op.mul(&mut w, &t);
        }
        for &i in &free {
            let ti = t[i];
            let mut acc = (d.m[i * nv + i] + diag_of(i) + drag(i, i)) * ti;
            for &c in &d.m_rows[i] {
                let mv = if e.fluid.is_some() {
                    d.m[i * nv + c] + drag(i, c)
                } else {
                    d.m[i * nv + c]
                };
                acc += mv * t[c];
                w[c] += mv * ti;
            }
            w[i] += acc;
        }
        let mut q = forward(&w);
        for &i in &e.dofid {
            for r in i..i + 3 {
                q[r] += t[r];
            }
        }
        let pq = mj_dot(&p, &q, nv);
        if pq <= 0.0 {
            break;
        }
        let alpha = rho / pq;
        let mut rho_new = 0.0;
        for i in 0..nv {
            x[i] += alpha * t[i];
            rt[i] -= alpha * q[i];
            rho_new += dd[i] * rt[i] * rt[i];
        }
        if rho_new <= 0.0 {
            break;
        }
        // The true residual `(D + L)·rt`, only when it may have converged.
        if ratio * rho_new < 4.0 * tol || rho_new < 1e-4 * rho_check || it + 1 == m.opt.iterations {
            let mut r = vec![0.0; nv];
            for q in &rows {
                let (i, o, v) = (q.i, q.pos, &q.v);
                let s = q.sum((0..o).step_by(3), &rt);
                r[i] = s[0] + dd[i] * rt[i];
                r[i + 1] = s[1] + v[1][o] * rt[i] + dd[i + 1] * rt[i + 1];
                r[i + 2] = s[2] + v[2][o] * rt[i] + v[2][o + 1] * rt[i + 1] + dd[i + 2] * rt[i + 2];
            }
            for &i in &free {
                let ri = dd[i] * rt[i];
                r[i] = ri;
                for &c in d.m_rows[i].iter().filter(|_| ri != 0.0) {
                    r[c] += qh[i * nv + c] * ri;
                }
            }
            let rr = mj_dot(&r, &r, nv);
            if rr < tol {
                break;
            }
            ratio = rr / rho_new;
            rho_check = rho_new;
        }
        let beta = rho_new / rho;
        for i in 0..nv {
            p[i] = dd[i] * rt[i] + beta * p[i];
        }
        rho = rho_new;
    }
    true
}

/// The sparse Cholesky factor `LᵀL` of the cloths' `M + K`
/// (`effCholFill`), by 3×3 blocks in elimination order. A block of `K`
/// with no place in the pattern goes to the diagonal by its absolute sums,
/// so the matrix factored stays positive definite.
#[derive(Debug)]
struct Chol {
    /// Each covered point's place in the order.
    perm: Vec<usize>,
    /// Each row block's columns, ascending, its own last, and its values:
    /// a 3-row strip, `3·cols` wide.
    cols: Vec<Vec<usize>>,
    val: Vec<[Vec<f64>; 3]>,
}

impl Chol {
    fn new(m: &Model, d: &Data, e: &Efm) -> Option<Self> {
        let ec = m.efm.as_ref()?;
        let dofid = &e.dofid;
        let nb = dofid.len();
        let order: Vec<usize> = ec
            .perm
            .iter()
            .filter_map(|i| dofid.binary_search(i).ok())
            .collect();
        if order.len() != nb {
            return None;
        }
        let mut perm = vec![0; nb];
        for (p, &k) in order.iter().enumerate() {
            perm[k] = p;
        }
        let allowed = factor_edges(m, d, ec, dofid);
        if allowed.iter().all(|a| a.is_empty()) {
            return None;
        }
        // The blocked symbolic factorization (`mju_cholFactorSymbolicBlocked`):
        // `below[q]` the rows that hold column q, in the walks' order.
        let mut cols: Vec<Vec<usize>> = vec![Vec::new(); nb];
        let mut below: Vec<Vec<usize>> = vec![Vec::new(); nb];
        let mut parent = vec![usize::MAX; nb];
        let mut flag: Vec<usize> = (0..nb).collect();
        for q in (0..nb).rev() {
            let mut upper: Vec<usize> = allowed[order[q]]
                .iter()
                .map(|&a| perm[a])
                .filter(|&p| p > q)
                .collect();
            upper.sort_unstable();
            for mut p in upper {
                while flag[p] != q {
                    flag[p] = q;
                    cols[p].push(q);
                    below[q].push(p);
                    if parent[p] == usize::MAX {
                        parent[p] = q;
                        break;
                    }
                    p = parent[p];
                }
            }
        }
        for (p, c) in cols.iter_mut().enumerate() {
            c.reverse();
            c.push(p);
        }
        let mut f = Chol {
            perm,
            val: cols
                .iter()
                .map(|c| std::array::from_fn(|_| vec![0.0; 3 * c.len()]))
                .collect(),
            cols,
        };
        f.fill(m, d, e);
        f.factor(&below).then_some(f)
    }

    fn fill(&mut self, m: &Model, d: &Data, e: &Efm) {
        let nv = m.nv;
        let k = &e.k;
        let mut blk = vec![usize::MAX; nv];
        for (s, &i) in e.dofid.iter().enumerate() {
            blk[i..i + 3].fill(s);
        }
        for (s, &i) in e.dofid.iter().enumerate() {
            let p = self.perm[s];
            let nob = 3 * (self.cols[p].len() - 1);
            let mut drop: Vec<(usize, [f64; 6])> = Vec::new();
            let mut n = 0;
            while n < k.rownnz[i] {
                let t = blk[k.colind[k.rowadr[i] + n]];
                if t == usize::MAX {
                    n += 1;
                    continue;
                }
                let kv: [&[f64]; 3] = std::array::from_fn(|a| &k.val[k.rowadr[i + a] + n..][..3]);
                n += 3;
                let pq = self.perm[t];
                if t == s {
                    for a in 0..3 {
                        for b in 0..=a {
                            self.val[p][a][nob + b] += kv[a][b];
                        }
                    }
                } else if pq > p {
                    continue;
                } else if let Ok(j) = self.cols[p].binary_search(&pq) {
                    for a in 0..3 {
                        for b in 0..3 {
                            self.val[p][a][3 * j + b] += kv[a][b];
                        }
                    }
                } else {
                    let mut acc = [0.0; 6];
                    for a in 0..3 {
                        for b in 0..3 {
                            let av = kv[a][b].abs();
                            acc[a] += av;
                            acc[3 + b] += av;
                        }
                    }
                    drop.push((pq, acc));
                }
            }
            for a in 0..3 {
                for c in d.m_rows[i + a]
                    .iter()
                    .copied()
                    .chain([i + a])
                    .filter(|&c| c >= i)
                {
                    let drag = e.fluid.as_ref().map_or(0.0, |f| f[(i + a) * nv + c]);
                    self.val[p][a][nob + c - i] += d.m[(i + a) * nv + c] + drag;
                }
                if let Some(diag) = &e.diag {
                    self.val[p][a][nob + a] += diag[i + a];
                }
            }
            for (q, acc) in drop {
                let nq = 3 * (self.cols[q].len() - 1);
                for a in 0..3 {
                    self.val[p][a][nob + a] += acc[a];
                    self.val[q][a][nq + a] += acc[3 + a];
                }
            }
        }
        // Tendons and actuators on one dof.
        for r in &e.rank1[..e.ncoupling] {
            if let ([c], [v]) = (&r.cols[..], &r.val[..])
                && blk[*c] != usize::MAX
            {
                let p = self.perm[blk[*c]];
                let a = c - e.dofid[blk[*c]];
                let nob = 3 * (self.cols[p].len() - 1);
                self.val[p][a][nob + a] += r.scale * v * v;
            }
        }
        // IPC's friction between points that are all here, where they share
        // a block.
        for r in e
            .con
            .iter()
            .filter(|r| r.scale > 0.0 && r.cols.iter().all(|&c| blk[c] != usize::MAX))
        {
            let mut w: Vec<(usize, V3)> = Vec::new();
            for (&c, v) in r.cols.iter().zip(&r.val) {
                let k = blk[c];
                let at = w.iter().position(|x| x.0 == k).unwrap_or_else(|| {
                    w.push((k, [0.0; 3]));
                    w.len() - 1
                });
                w[at].1[c - e.dofid[k]] += v;
            }
            for u in 0..w.len() {
                let (pu, wu) = (self.perm[w[u].0], w[u].1);
                let nob = 3 * (self.cols[pu].len() - 1);
                for a in 0..3 {
                    for b in 0..=a {
                        self.val[pu][a][nob + b] += (r.scale * wu[a]) * wu[b];
                    }
                }
                for &(kv, wv) in &w[..u] {
                    let pv = self.perm[kv];
                    let (ph, pl, wh, wl) = if pu > pv {
                        (pu, pv, wu, wv)
                    } else {
                        (pv, pu, wv, wu)
                    };
                    let Ok(j) = self.cols[ph].binary_search(&pl) else {
                        continue;
                    };
                    for a in 0..3 {
                        for b in 0..3 {
                            self.val[ph][a][3 * j + b] += (r.scale * wh[a]) * wl[b];
                        }
                    }
                }
            }
        }
    }

    /// `effCholNumericBlocked`: from the last block row up; false when the
    /// matrix is not positive definite.
    fn factor(&mut self, below: &[Vec<usize>]) -> bool {
        let mut maxdiag = 0.0f64;
        for v in &self.val {
            let nob = v[0].len() - 3;
            for a in 0..3 {
                maxdiag = maxdiag.max(v[a][nob + a]);
            }
        }
        let mindiag = MINVAL.max(1e-12 * maxdiag);
        let mut full = true;
        for p in (0..self.cols.len()).rev() {
            let mut own = std::mem::take(&mut self.val[p]);
            let ci = &self.cols[p];
            let nob = 3 * (ci.len() - 1);
            for &q in &below[p] {
                let (qc, qv) = (&self.cols[q], &self.val[q]);
                let off = qc.binary_search(&p).unwrap();
                let l: [[f64; 3]; 3] =
                    std::array::from_fn(|r| std::array::from_fn(|c| qv[r][3 * off + c]));
                let mut j = 0;
                for (o, &col) in qc[..off].iter().enumerate() {
                    while ci[j] != col {
                        j += 1;
                    }
                    for b in 0..3 {
                        let (y0, y1, y2) = (qv[0][3 * o + b], qv[1][3 * o + b], qv[2][3 * o + b]);
                        for a in 0..3 {
                            own[a][3 * j + b] -= l[0][a] * y0 + l[1][a] * y1 + l[2][a] * y2;
                        }
                    }
                }
                for a in 0..3 {
                    for b in 0..=a {
                        own[a][nob + b] -=
                            l[0][a] * l[0][b] + l[1][a] * l[1][b] + l[2][a] * l[2][b];
                    }
                }
            }
            for a in (0..3).rev() {
                let mut diag = own[a][nob + a];
                if diag < mindiag {
                    diag = mindiag;
                    full = false;
                }
                let lrr = diag.sqrt();
                let inv = 1.0 / lrr;
                for x in &mut own[a][..nob + a] {
                    *x *= inv;
                }
                own[a][nob + a] = lrr;
                for e in 0..a {
                    let le = own[a][nob + e];
                    if le == 0.0 {
                        continue;
                    }
                    for i in 0..nob + e + 1 {
                        own[e][i] -= le * own[a][i];
                    }
                }
            }
            self.val[p] = own;
        }
        full
    }

    /// `effCholApply`: `out` at the points' dofs; those that are not here
    /// (`effCholApplyIsland`) count as zeros.
    fn solve(&self, dofid: &[usize], b: &[f64], out: &mut [f64]) {
        let nb = self.cols.len();
        let mut x: Vec<V3> = vec![[0.0; 3]; nb];
        for (k, &i) in dofid.iter().enumerate().filter(|x| *x.1 != usize::MAX) {
            x[self.perm[k]] = [b[i], b[i + 1], b[i + 2]];
        }
        for p in (0..nb).rev() {
            let [l0, l1, l2] = &self.val[p];
            let nob = l0.len() - 3;
            let r = x[p];
            let x2 = r[2] / l2[nob + 2];
            let x1 = (r[1] - l2[nob + 1] * x2) / l1[nob + 1];
            let x0 = (r[0] - l2[nob] * x2 - l1[nob] * x1) / l0[nob];
            x[p] = [x0, x1, x2];
            for (j, &q) in self.cols[p][..nob / 3].iter().enumerate() {
                for c in 0..3 {
                    x[q][c] -= l0[3 * j + c] * x0 + l1[3 * j + c] * x1 + l2[3 * j + c] * x2;
                }
            }
        }
        for p in 0..nb {
            let v = &self.val[p];
            let nob = v[0].len() - 3;
            let mut s = [0.0; 3];
            for (j, &q) in self.cols[p][..nob / 3].iter().enumerate() {
                let y = x[q];
                for r in 0..3 {
                    s[r] += v[r][3 * j] * y[0] + v[r][3 * j + 1] * y[1] + v[r][3 * j + 2] * y[2];
                }
            }
            let r = x[p];
            let x0 = (r[0] - s[0]) / v[0][nob];
            let x1 = (r[1] - s[1] - v[1][nob] * x0) / v[1][nob + 1];
            let x2 = (r[2] - s[2] - v[2][nob] * x0 - v[2][nob + 1] * x1) / v[2][nob + 2];
            x[p] = [x0, x1, x2];
        }
        for (k, &i) in dofid.iter().enumerate().filter(|x| *x.1 != usize::MAX) {
            out[i..i + 3].copy_from_slice(&x[self.perm[k]]);
        }
    }
}
