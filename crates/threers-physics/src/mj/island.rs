//! Constraint islands (`engine_island.c`): kinematic trees joined by the
//! constraints between them. MuJoCo solves each island on its own — its
//! own convergence test, its own scale, its own shuffle for PGS — and
//! leaves unconstrained trees at their smooth acceleration.

use super::constraint::EfcType;
use super::model::*;
use super::Data;

/// The islands of the current constraints: each one's dofs and
/// constraint rows, both ascending.
#[derive(Debug, Clone, Default)]
pub struct Islands {
    pub dofs: Vec<Vec<usize>>,
    pub efcs: Vec<Vec<usize>>,
}

fn root(parent: &mut [i64], mut t: usize) -> usize {
    while parent[t] as usize != t {
        let p = parent[t] as usize;
        parent[t] = parent[p];
        t = p;
    }
    t
}

/// `mj_dsuMerge`: join two trees (`None`: the static world), the smaller
/// root winning.
fn merge(parent: &mut [i64], t1: Option<usize>, t2: Option<usize>) {
    let (t1, t2) = match (t1, t2) {
        (None, None) => return,
        (None, Some(t)) | (Some(t), None) => (t, t),
        (Some(a), Some(b)) => (a, b),
    };
    for t in [t1, t2] {
        if parent[t] == -1 {
            parent[t] = t as i64;
        }
    }
    let (r1, r2) = (root(parent, t1), root(parent, t2));
    if r1 < r2 {
        parent[r2] = r1 as i64;
    } else if r2 < r1 {
        parent[r1] = r2 as i64;
    }
}

/// The trees a constraint row touches (`treeIterInit`/`treeNext`):
/// known for friction, limits, contacts, connects and welds; otherwise
/// read off the row's Jacobian, a tree at a time.
fn row_trees(m: &Model, d: &Data, i: usize) -> Vec<Option<usize>> {
    let id = d.efc_id[i];
    let tree = |b: usize| m.body_treeid[b];
    match d.efc_type[i] {
        EfcType::FrictionDof => return vec![Some(m.dof_treeid[id])],
        EfcType::LimitJoint => return vec![Some(m.dof_treeid[m.joints[id].dofadr])],
        // All the trees awake that the tendon pulls on, so that its bends'
        // rows share an island (`unionTendonTrees`).
        EfcType::FrictionCapstan => {
            let mut out = Vec::new();
            for k in super::derivative::tendon_j_colind(m, d.cap_tendonid[id]) {
                let t = Some(m.dof_treeid[k]);
                if d.tree_awake[m.dof_treeid[k]] && out.last() != Some(&t) {
                    out.push(t);
                }
            }
            return out;
        }
        EfcType::ContactFrictionless | EfcType::ContactPyramidal | EfcType::ContactElliptic => {
            let c = &d.contacts[id];
            if c.flex == [None, None] {
                let [g1, g2] = c.geom;
                return vec![tree(m.geoms[g1].body), tree(m.geoms[g2].body)];
            }
            // With a flex, by the bodies on both sides where the rows are
            // dense: a row can be zero at a body that the contact moves
            // (`unionContactTrees`).
            if d.efc_cols.is_empty() {
                let mut out: Vec<Option<usize>> = Vec::new();
                for side in 0..2 {
                    let turning = super::rod::contact_bodies(m, c, side);
                    for b in c
                        .side_weights(m, d, side)
                        .into_iter()
                        .map(|(b, _)| b)
                        .chain(turning)
                    {
                        if let Some(t) = tree(b)
                            && !out.contains(&Some(t))
                        {
                            out.push(Some(t));
                        }
                    }
                }
                return out;
            }
        }
        EfcType::Equality => {
            let e = &m.equalities[id];
            if matches!(e.ty, EqType::Connect | EqType::Weld) {
                let body = |o: usize| if e.sites { m.sites[o].body } else { o };
                return vec![tree(body(e.obj1)), tree(body(e.obj2.unwrap_or(0)))];
            }
        }
        _ => {}
    }
    let nv = m.nv;
    // Sparse: over the row's pattern, zeros included.
    if !d.efc_cols.is_empty() {
        let mut out = Vec::new();
        let mut prev = None;
        for &k in &d.efc_cols[i] {
            let t = m.dof_treeid[k];
            if prev != Some(t) {
                out.push(Some(t));
                prev = Some(t);
            }
        }
        return out;
    }
    let row = &d.efc_j[i * nv..(i + 1) * nv];
    let mut out = Vec::new();
    let mut prev = None;
    let mut j = 0;
    while j < nv {
        if row[j] != 0.0 {
            let t = m.dof_treeid[j];
            if prev != Some(t) {
                out.push(Some(t));
                prev = Some(t);
            }
            j = m.tree_dofadr[t] + m.tree_dofnum[t];
            continue;
        }
        j += 1;
    }
    out
}

/// Find the islands (`mj_island`); `None` when islands are off or there
/// are no constraints.
pub fn find(m: &Model, d: &Data) -> Option<Islands> {
    let nefc = d.efc_type.len();
    if !m.opt.island || nefc == 0 {
        return None;
    }
    let ntree = m.tree_dofadr.len();
    let mut parent = vec![-1i64; ntree];
    let mut efc_tree = vec![0usize; nefc];
    let mut last: Option<(EfcType, usize)> = None;
    for i in 0..nefc {
        let key = (d.efc_type[i], d.efc_id[i]);
        // A flex equality's rows each touch their own vertices.
        let flex_eq = d.efc_type[i] == EfcType::Equality
            && matches!(
                m.equalities[d.efc_id[i]].ty,
                EqType::Flex | EqType::FlexVert
            );
        if i > 0 && last == Some(key) && !flex_eq {
            efc_tree[i] = efc_tree[i - 1];
            continue;
        }
        last = Some(key);
        let trees = row_trees(m, d, i);
        let t1 = trees.first().copied().flatten();
        let t2 = trees.get(1).copied().flatten();
        efc_tree[i] = t1.or(t2)?;
        if trees.len() < 2 {
            merge(&mut parent, t1, None);
        } else {
            for w in trees.windows(2) {
                merge(&mut parent, w[0], w[1]);
            }
        }
    }
    // An elastic flex couples all its vertices without a row saying so:
    // its trees join (a star about the first).
    // (A viscous particle flex only under the metric: otherwise its
    // viscosity is explicit, and its particles stay apart.)
    let metric = super::efm::is_metric(m);
    for fi in (0..m.flexes.len())
        .filter(|&fi| m.flexes[fi].stiff_possible() || (metric && m.flexes[fi].visc_possible()))
    {
        let mut t1: Option<usize> = None;
        for b in super::sleep::flex_bodies(m, fi) {
            let Some(t2) = m.body_treeid[b] else { continue };
            if Some(t2) == t1 || !d.tree_awake.get(t2).copied().unwrap_or(true) {
                continue;
            }
            match t1 {
                None => t1 = Some(t2),
                Some(_) => merge(&mut parent, t1, Some(t2)),
            }
        }
    }
    // So do the trees a tendon's or an actuator's metric term couples.
    if super::efm::couplings(m) {
        let awake = |t: &usize| d.tree_awake.get(*t).copied().unwrap_or(true);
        let mut star = |trees: Vec<usize>| {
            for w in trees.windows(2).filter(|w| w[0] != w[1]) {
                merge(&mut parent, Some(trees[0]), Some(w[1]));
            }
        };
        let of_tendon = |t: usize| -> Vec<usize> {
            let cols = super::derivative::tendon_j_colind(m, t);
            cols.into_iter()
                .map(|k| m.dof_treeid[k])
                .filter(awake)
                .collect()
        };
        for t in (0..m.tendons.len()).filter(|&t| super::efm::tendon_possible(m, t)) {
            star(of_tendon(t));
        }
        for (i, a) in m.actuators.iter().enumerate() {
            if !super::efm::actuator_possible(m, i) {
                continue;
            }
            let pair = |a: usize, b: usize| -> Vec<usize> {
                let t = [a, b].map(|s| m.body_treeid[m.sites[s].body]);
                if let [Some(a), Some(b)] = t
                    && awake(&a)
                    && awake(&b)
                {
                    vec![a, b]
                } else {
                    Vec::new()
                }
            };
            star(match a.trn {
                Trn::Tendon(t) => of_tendon(t),
                Trn::Site {
                    site,
                    refsite: Some(r),
                } => pair(site, r),
                Trn::SliderCrank { crank, slider, .. } => pair(crank, slider),
                Trn::So3Site { site, refsite } => pair(site, refsite),
                _ => Vec::new(),
            });
        }
    }
    // Islands numbered by their smallest tree.
    let mut tree_island = vec![usize::MAX; ntree];
    let mut nisland = 0;
    for t in 0..ntree {
        if parent[t] == -1 {
            continue;
        }
        let r = root(&mut parent, t);
        if r == t {
            tree_island[t] = nisland;
            nisland += 1;
        } else {
            tree_island[t] = tree_island[r];
        }
    }
    if nisland == 0 {
        return None;
    }
    let mut islands = Islands {
        dofs: vec![Vec::new(); nisland],
        efcs: vec![Vec::new(); nisland],
    };
    for dof in 0..m.nv {
        let k = tree_island[m.dof_treeid[dof]];
        if k != usize::MAX {
            islands.dofs[k].push(dof);
        }
    }
    for (i, &t) in efc_tree.iter().enumerate() {
        islands.efcs[tree_island[t]].push(i);
    }
    Some(islands)
}

/// One island's share of the solver's inputs, as a [`Data`] of its own:
/// its dofs' rows and columns of the mass matrix and its factor, its
/// constraint rows over its dofs.
pub fn restrict(d: &Data, nv: usize, dofs: &[usize], rows: &[usize]) -> Data {
    let ni = dofs.len();
    let pick = |v: &[f64]| dofs.iter().map(|&k| v[k]).collect::<Vec<f64>>();
    let pick_rows = |v: &[f64]| rows.iter().map(|&i| v[i]).collect::<Vec<f64>>();
    let mut s = d.clone();
    s.qacc = pick(&d.qacc);
    s.qacc_smooth = pick(&d.qacc_smooth);
    s.qacc_warmstart = pick(&d.qacc_warmstart);
    s.qfrc_smooth = pick(&d.qfrc_smooth);
    s.qfrc_constraint = pick(&d.qfrc_constraint);
    let square = |v: &[f64]| {
        let mut out = vec![0.0; ni * ni];
        for (a, &i) in dofs.iter().enumerate() {
            for (b, &j) in dofs.iter().enumerate() {
                out[a * ni + b] = v[i * nv + j];
            }
        }
        out
    };
    s.m = square(&d.m);
    s.qld = square(&d.qld);
    s.qld_diaginv = pick(&d.qld_diaginv);
    let mut local = vec![usize::MAX; nv];
    for (a, &k) in dofs.iter().enumerate() {
        local[k] = a;
    }
    s.m_rows = dofs
        .iter()
        .map(|&k| d.m_rows[k].iter().map(|&c| local[c]).collect())
        .collect();
    s.efc_j = rows
        .iter()
        .flat_map(|&i| dofs.iter().map(move |&k| d.efc_j[i * nv + k]))
        .collect();
    s.efm = d
        .efm
        .as_ref()
        .map(|e| Box::new(super::efm::restrict(e, dofs, &local)));
    // Island dofs keep the global order, so the patterns map across.
    s.efc_cols = if d.efc_cols.is_empty() {
        Vec::new()
    } else {
        rows.iter()
            .map(|&i| d.efc_cols[i].iter().map(|&k| local[k]).collect())
            .collect()
    };
    s.efc_pos = pick_rows(&d.efc_pos);
    s.efc_margin = pick_rows(&d.efc_margin);
    s.efc_frictionloss = pick_rows(&d.efc_frictionloss);
    s.efc_d = pick_rows(&d.efc_d);
    s.efc_r = pick_rows(&d.efc_r);
    s.efc_aref = pick_rows(&d.efc_aref);
    s.efc_b = pick_rows(&d.efc_b);
    s.efc_force = pick_rows(&d.efc_force);
    s.efc_type = rows.iter().map(|&i| d.efc_type[i]).collect();
    s.efc_id = rows.iter().map(|&i| d.efc_id[i]).collect();
    s.efc_state = rows.iter().map(|&i| d.efc_state[i]).collect();
    s.ne = rows
        .iter()
        .filter(|&&i| d.efc_type[i] == EfcType::Equality)
        .count();
    s.nf = rows
        .iter()
        .filter(|&&i| {
            matches!(
                d.efc_type[i],
                EfcType::FrictionDof | EfcType::FrictionTendon | EfcType::FrictionCapstan
            )
        })
        .count();
    s
}
