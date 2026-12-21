//! Sleeping (`engine_sleep.c`): kinematic trees that have stayed still for
//! a while are put to sleep an island at a time — their velocities and
//! accelerations zeroed, their contacts with the world and with other
//! sleepers skipped, their constraint rows left out, their sensors left
//! as they were — and woken whole when something awake touches them, a
//! tendon limit or an equality ties them to the awake, or their state is
//! changed from outside.
//!
//! `tree_asleep[t]` is MuJoCo's: negative for an awake tree, counting up
//! from `-(1 + MINAWAKE)` to `-1` as it rests; otherwise the next tree in
//! its sleeping island's cycle.

use super::constraint::EfcType;
use super::math::MINVAL;
use super::model::*;
use super::Data;

/// Steps a tree must rest before it may sleep (`mjMINAWAKE`).
pub const MINAWAKE: i32 = 10;
/// `tree_asleep` of a fully awake tree.
pub const AWAKE: i32 = -(1 + MINAWAKE);

/// A sleep state (`mjtSleepState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Static,
    Asleep,
    Awake,
}

/// Whether sleeping filters the pipeline this step: on, and something asleep.
pub fn filtering(m: &Model, d: &Data) -> bool {
    m.opt.sleep && d.ntree_awake < m.tree_dofadr.len()
}

/// The arrays derived from `tree_asleep` (`mj_updateSleepInit`).
pub fn update(m: &Model, d: &mut Data, static_awake: bool) {
    let ntree = m.tree_dofadr.len();
    d.tree_awake = (0..ntree).map(|t| d.tree_asleep[t] < 0).collect();
    d.ntree_awake = d.tree_awake.iter().filter(|a| **a).count();
    d.body_awake = (0..m.bodies.len())
        .map(|i| match m.body_treeid[i] {
            None => {
                let root = m.bodies[i].rootid;
                if m.bodies[root].mocapid.is_some() || static_awake {
                    State::Awake
                } else {
                    State::Static
                }
            }
            Some(t) => {
                if d.tree_awake[t] {
                    State::Awake
                } else {
                    State::Asleep
                }
            }
        })
        .collect();
}

/// Whether tree `t` is still enough to sleep (`treeCanSleep`): allowed,
/// nothing applied to it, every dof slower than `tol` (scaled by its
/// length), or exactly still when `tol` is zero.
fn can_sleep(m: &Model, d: &Data, t: usize, tol: f64) -> bool {
    if matches!(m.tree_sleep_policy[t], 1 | 3) {
        return false;
    }
    let (ba, bn) = (m.tree_bodyadr[t], m.tree_bodynum[t]);
    if d.xfrc_applied[ba..ba + bn]
        .iter()
        .any(|x| x.iter().any(|v| v.to_bits() != 0))
    {
        return false;
    }
    let (adr, num) = (m.tree_dofadr[t], m.tree_dofnum[t]);
    if d.qfrc_applied[adr..adr + num]
        .iter()
        .any(|v| v.to_bits() != 0)
    {
        return false;
    }
    if tol != 0.0 {
        let mut max = 0.0f64;
        for i in adr..adr + num {
            max = max.max(m.dof_length[i] * d.qvel[i].abs());
            if max >= tol {
                return false;
            }
        }
        true
    } else {
        d.qvel[adr..adr + num].iter().all(|v| v.to_bits() == 0)
    }
}

/// The smallest tree of the sleeping cycle through `i` (`mj_sleepCycle`).
fn cycle(tree_asleep: &[i32], i: usize) -> Option<usize> {
    let n = tree_asleep.len();
    let (mut smallest, mut current) = (i, i);
    for _ in 0..=n {
        let next = usize::try_from(tree_asleep[current]).ok()?;
        smallest = smallest.min(next);
        current = next;
        if current == i {
            return Some(smallest);
        }
    }
    None
}

/// Wake tree `i` and its whole cycle to `wakeval` (`mj_wakeIsland`); an
/// awake tree only takes the earlier of the two counts.
fn wake_island(tree_asleep: &mut [i32], i: usize, wakeval: i32) -> usize {
    if tree_asleep[i] < 0 {
        tree_asleep[i] = tree_asleep[i].min(wakeval);
        return 0;
    }
    let mut n = 0;
    let mut current = i;
    loop {
        let next = tree_asleep[current] as usize;
        tree_asleep[current] = wakeval;
        n += 1;
        current = next;
        if current == i || n >= tree_asleep.len() {
            break;
        }
    }
    n
}

/// Under the integrators without a metric, flexes no constraint holds
/// cannot sleep (`wakeNonMetricFlex`): their sleeping trees are woken (when
/// `wake`), the awake ones' counts start over.
fn wake_non_metric_flex(m: &Model, d: &mut Data, wake: bool) -> usize {
    let mut n = 0;
    if super::efm::is_metric(m) {
        return 0;
    }
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.edge_equality != 0 || !f.possible() {
            continue;
        }
        for b in flex_bodies(m, fi) {
            let Some(t) = m.body_treeid[b] else { continue };
            if d.tree_asleep[t] >= 0 {
                if wake {
                    n += wake_island(&mut d.tree_asleep, t, AWAKE);
                }
            } else {
                d.tree_asleep[t] = AWAKE;
            }
        }
    }
    n
}

/// Wake sleepers changed from outside (`mj_wake`): moved (the kinematics
/// marked their trees), pushed.
pub fn wake(m: &Model, d: &mut Data) -> bool {
    let ntree = m.tree_dofadr.len();
    if !m.opt.sleep {
        if d.ntree_awake < ntree {
            d.tree_asleep.iter_mut().for_each(|t| *t = AWAKE);
            return true;
        }
        return false;
    }
    let mut n = 0;
    if d.ntree_awake < ntree {
        n += wake_non_metric_flex(m, d, true);
    }
    for t in 0..ntree {
        if d.tree_asleep[t] < 0 {
            continue;
        }
        if d.tree_awake[t] || !can_sleep(m, d, t, 0.0) {
            n += wake_island(&mut d.tree_asleep, t, AWAKE);
        }
    }
    n > 0
}

/// Wake sleepers touched by the awake (`mj_wakeCollision`).
pub fn wake_collision(m: &Model, d: &mut Data) -> bool {
    if !m.opt.sleep {
        return false;
    }
    let mut n = 0;
    for i in 0..d.contacts.len() {
        // A flex side by a representative body (`mj_flexBody`).
        let c = &d.contacts[i];
        let (b1, b2) = (c.body(m, 0), c.body(m, 1));
        let (t1, t2) = (m.body_treeid[b1], m.body_treeid[b2]);
        let (t1, t2) = match (t1, t2) {
            (Some(a), Some(b)) => (a, b),
            _ => {
                let (t, b) = if t1.is_none() { (t2, b1) } else { (t1, b2) };
                if let Some(t) = t
                    && !d.tree_awake[t]
                    && d.body_awake[b] == State::Awake
                {
                    n += wake_island(&mut d.tree_asleep, t, AWAKE);
                }
                continue;
            }
        };
        let (a1, a2) = (d.tree_awake[t1], d.tree_awake[t2]);
        if a1 == a2 {
            continue;
        }
        let (sleeping, wakeval) = if a1 {
            (t2, d.tree_asleep[t1])
        } else {
            (t1, d.tree_asleep[t2])
        };
        n += wake_island(&mut d.tree_asleep, sleeping, wakeval);
    }
    n > 0
}

/// How many of a tendon's limits are near or past (`tendonLimit`).
fn tendon_limit(t: &Tendon, len: f64) -> usize {
    if !t.limited {
        return 0;
    }
    (len - t.range[0] < t.margin) as usize + (t.range[1] - len < t.margin) as usize
}

/// Wake sleepers a tendon with a limit near or with dry friction ties to
/// the awake (`mj_wakeTendon`).
pub fn wake_tendon(m: &Model, d: &mut Data) -> bool {
    if !m.opt.sleep {
        return false;
    }
    let mut n = 0;
    for (i, t) in m.tendons.iter().enumerate() {
        let trees = &m.tendon_trees[i];
        // One the discrete metric holds ties all its trees, limit or not.
        let metric = super::efm::is_metric(m) && super::efm::tendon_possible(m, i);
        if trees.len() > 2 && metric {
            let awake = trees.iter().filter(|&&t| d.tree_awake[t]);
            if let Some(wakeval) = awake.map(|&t| d.tree_asleep[t]).min() {
                for &t in trees {
                    if d.tree_asleep[t] >= 0 {
                        n += wake_island(&mut d.tree_asleep, t, wakeval);
                    }
                }
            }
            continue;
        }
        if trees.len() != 2 {
            continue;
        }
        let (t1, t2) = (trees[0], trees[1]);
        // (`tendonHasActiveCapstan`)
        let friction = m.opt.constraint
            && m.opt.frictionloss
            && (t.frictionloss > 0.0
                || (d.tree_awake[t1] != d.tree_awake[t2]
                    && (t.capadr..t.capadr + t.capnum).any(|c| {
                        d.cap_beta[c] > 0.0
                            && d.ten_jslip[c * m.nv..(c + 1) * m.nv]
                                .iter()
                                .any(|x| *x != 0.0)
                    })));
        let limit = m.opt.constraint && m.opt.limit && tendon_limit(t, d.ten_length[i]) != 0;
        if !limit && !friction && !metric {
            continue;
        }
        let (a1, a2) = (d.tree_awake[t1], d.tree_awake[t2]);
        if a1 != a2 {
            let (sleeping, wakeval) = if a1 {
                (t2, d.tree_asleep[t1])
            } else {
                (t1, d.tree_asleep[t2])
            };
            n += wake_island(&mut d.tree_asleep, sleeping, wakeval);
        }
    }
    n > 0
}

/// Wake sleepers an equality ties to the awake or to another sleeping
/// island (`mj_wakeEquality`).
pub fn wake_equality(m: &Model, d: &mut Data) -> bool {
    if !m.opt.sleep {
        return false;
    }
    let mut n = 0;
    for (i, e) in m.equalities.iter().enumerate() {
        if !d.eq_active[i] {
            continue;
        }
        let (b1, b2) = match e.ty {
            EqType::Connect | EqType::Weld => {
                let body = |o: usize| if e.sites { m.sites[o].body } else { o };
                (Some(body(e.obj1)), Some(body(e.obj2.unwrap_or(0))))
            }
            EqType::Joint => (
                Some(m.joints[e.obj1].body),
                e.obj2.map(|j| m.joints[j].body),
            ),
            // A flex's equality: when any of its trees is awake, wake every
            // sleeping island it spans, to the most awake count.
            EqType::Flex | EqType::FlexVert | EqType::FlexStrain => {
                let bodies = flex_bodies(m, e.obj1);
                let trees: Vec<usize> = bodies.iter().filter_map(|&b| m.body_treeid[b]).collect();
                let wakeval = trees
                    .iter()
                    .filter(|&&t| d.tree_awake[t])
                    .map(|&t| d.tree_asleep[t].min(0))
                    .min();
                if let Some(wakeval) = wakeval {
                    for &t in &trees {
                        if d.tree_asleep[t] >= 0 {
                            n += wake_island(&mut d.tree_asleep, t, wakeval);
                        }
                    }
                }
                continue;
            }
            _ => continue,
        };
        let state = |b: Option<usize>| match b {
            None => State::Static,
            Some(b) => match m.body_treeid[b] {
                Some(t) => {
                    if d.tree_awake[t] {
                        State::Awake
                    } else {
                        State::Asleep
                    }
                }
                None => d.body_awake[b],
            },
        };
        let (s1, s2) = (state(b1), state(b2));
        let tree = |b: Option<usize>| b.and_then(|b| m.body_treeid[b]);
        let (t1, t2) = (tree(b1), tree(b2));
        if s1 != State::Asleep && s2 != State::Asleep {
            continue;
        }
        if s1 == State::Static || s2 == State::Static || t1 == t2 {
            continue;
        }
        if s1 == State::Asleep && s2 == State::Asleep {
            let (t1, t2) = (t1.unwrap(), t2.unwrap());
            if cycle(&d.tree_asleep, t1) != cycle(&d.tree_asleep, t2) {
                n += wake_island(&mut d.tree_asleep, t1, AWAKE);
                n += wake_island(&mut d.tree_asleep, t2, AWAKE);
            }
            continue;
        }
        let sleeping = if s1 == State::Asleep { t1 } else { t2 };
        n += wake_island(&mut d.tree_asleep, sleeping.unwrap(), AWAKE);
    }
    n > 0
}

/// Put trees to sleep as one cycle, their velocities and accelerations
/// zeroed (`mj_sleepTrees`).
fn sleep_trees(m: &Model, d: &mut Data, trees: &[usize]) {
    for (k, &t) in trees.iter().enumerate() {
        let next = trees[(k + 1) % trees.len()];
        d.tree_asleep[t] = next as i32;
        let (adr, num) = (m.tree_dofadr[t], m.tree_dofnum[t]);
        for i in adr..adr + num {
            d.qvel[i] = 0.0;
            d.qacc[i] = 0.0;
            d.cdof_dot[i] = [0.0; 6];
        }
        let (adr, num) = (m.tree_bodyadr[t], m.tree_bodynum[t]);
        for i in adr..adr + num {
            d.cvel[i] = [0.0; 6];
        }
    }
}

/// Count rest, and put islands whose trees have all rested long enough to
/// sleep (`mj_sleep`); how many trees fell asleep.
pub fn sleep(m: &Model, d: &mut Data) -> usize {
    if !m.opt.sleep {
        return 0;
    }
    let ntree = m.tree_dofadr.len();
    let islands: Vec<Vec<usize>> = d
        .islands
        .as_ref()
        .map(|isl| {
            isl.dofs
                .iter()
                .map(|dofs| {
                    let mut t: Vec<usize> = dofs.iter().map(|&k| m.dof_treeid[k]).collect();
                    t.dedup();
                    t
                })
                .collect()
        })
        .unwrap_or_default();
    if !d.efc_type.is_empty() && islands.is_empty() {
        return 0;
    }
    for t in 0..ntree {
        if d.tree_asleep[t] >= 0 {
            continue;
        }
        if can_sleep(m, d, t, m.opt.sleep_tolerance) {
            d.tree_asleep[t] += (d.tree_asleep[t] < -1) as i32;
        } else {
            d.tree_asleep[t] = AWAKE;
        }
    }
    wake_non_metric_flex(m, d, false);
    let mut n = 0;
    let mut in_island = vec![false; ntree];
    for trees in &islands {
        for &t in trees {
            in_island[t] = true;
        }
        if trees.iter().all(|&t| d.tree_asleep[t] == -1) {
            sleep_trees(m, d, trees);
            n += trees.len();
        }
    }
    for t in 0..ntree {
        if !in_island[t] && d.tree_asleep[t] == -1 {
            sleep_trees(m, d, &[t]);
            n += 1;
        }
    }
    n
}

/// Sleep at reset (`mj_resetData`): everything awake, then trees marked
/// `sleep="init"` put to sleep at the model's pose.
pub fn reset(m: &Model, d: &mut Data) {
    let ntree = m.tree_dofadr.len();
    d.tree_asleep = vec![AWAKE; ntree];
    if m.opt.sleep {
        update(m, d, true);
        let ninit = m.tree_sleep_policy.iter().filter(|p| **p == 5).count();
        if ninit > 0 {
            super::forward::forward(m, d);
            for t in 0..ntree {
                d.tree_asleep[t] = if m.tree_sleep_policy[t] == 5 {
                    -1
                } else {
                    AWAKE
                };
            }
            // Those that could not be slept are left awake.
            if sleep(m, d) != ninit {
                for t in 0..ntree {
                    if m.tree_sleep_policy[t] == 5 && d.tree_asleep[t] < 0 {
                        d.tree_asleep[t] = AWAKE;
                    }
                }
            }
            d.qacc_smooth.iter_mut().for_each(|x| *x = 0.0);
            d.qfrc_smooth.iter_mut().for_each(|x| *x = 0.0);
            // `mj_clearEfc`
            d.contacts.clear();
            super::constraint::clear(d);
        } else {
            // What static bodies need, which later steps leave alone.
            super::smooth::kinematics(m, d);
            super::smooth::com_pos(m, d);
            super::smooth::camlight(m, d, false);
            super::flex::kinematics(m, d);
            super::smooth::tendon(m, d);
        }
    }
    update(m, d, false);
}

/// A body's sleep state.
pub fn body(d: &Data, b: usize) -> State {
    d.body_awake[b]
}

/// A tendon's (`mj_tendonSleepState`).
pub fn tendon(m: &Model, d: &Data, i: usize) -> State {
    let trees = &m.tendon_trees[i];
    match trees.len() {
        0 => State::Static,
        1 => {
            if d.tree_awake[trees[0]] {
                State::Awake
            } else {
                State::Asleep
            }
        }
        2 => {
            if d.tree_awake[trees[0]] || d.tree_awake[trees[1]] {
                State::Awake
            } else {
                State::Asleep
            }
        }
        _ => State::Awake,
    }
}

/// The bodies carrying a flex's dofs: its nodes, or its vertices, and a
/// twisting rod's edges (`flexBodySlice`, `flexBodyAt`).
pub(crate) fn flex_bodies(m: &Model, fi: usize) -> Vec<usize> {
    let f = &m.flexes[fi];
    if f.order > 0 {
        return f.nodebody.clone();
    }
    let mut out = f.vertbody.clone();
    if super::rod::has_twist(f) {
        let edges = f.elem.len() / (f.dim + 1);
        out.extend(
            (0..edges)
                .filter_map(|c| super::rod::chain_twist_jnt(m, fi, c))
                .map(|j| m.joints[j].body),
        );
    }
    out
}

/// A flex's sleep state (`flexSleepState`): awake if any of its moving
/// bodies is.
pub fn flex(m: &Model, d: &Data, fi: usize) -> State {
    let mut state = State::Static;
    for b in flex_bodies(m, fi) {
        if m.body_treeid[b].is_some() {
            if d.body_awake[b] == State::Awake {
                return State::Awake;
            }
            state = State::Asleep;
        }
    }
    state
}

/// An equality's (`equalitySleepState`): asleep unless a side is awake.
pub fn equality(m: &Model, d: &Data, i: usize) -> State {
    let e = &m.equalities[i];
    let side = |o: Option<usize>| -> State {
        let Some(o) = o else { return State::Static };
        match e.ty {
            EqType::Connect | EqType::Weld => body(d, if e.sites { m.sites[o].body } else { o }),
            EqType::Joint => body(d, m.joints[o].body),
            EqType::Tendon => tendon(m, d, o),
            EqType::Flex | EqType::FlexVert | EqType::FlexStrain => flex(m, d, o),
        }
    };
    let s2 = match e.ty {
        EqType::Connect | EqType::Weld => side(Some(e.obj2.unwrap_or(0))),
        _ => side(e.obj2),
    };
    let s1 = side(Some(e.obj1));
    if s1 != State::Awake && s2 != State::Awake {
        State::Asleep
    } else {
        State::Awake
    }
}

/// Whether a constraint row of this type and object is left out because
/// what it binds sleeps.
pub fn row_asleep(m: &Model, d: &Data, ty: EfcType, id: usize) -> bool {
    match ty {
        EfcType::Equality => equality(m, d, id) == State::Asleep,
        EfcType::FrictionDof => body(d, m.dofs[id].body) == State::Asleep,
        EfcType::LimitJoint => body(d, m.joints[id].body) == State::Asleep,
        EfcType::FrictionTendon | EfcType::LimitTendon => tendon(m, d, id) == State::Asleep,
        _ => false,
    }
}

/// An actuator's (`mj_actuatorSleepState`): its transmission's.
pub fn actuator(m: &Model, d: &Data, i: usize) -> State {
    match m.actuators[i].trn {
        Trn::Joint(j) | Trn::JointInParent(j) => body(d, m.joints[j].body),
        Trn::SliderCrank { crank, slider, .. } => {
            let (s1, s2) = (body(d, m.sites[crank].body), body(d, m.sites[slider].body));
            if s1 == State::Awake || s2 == State::Awake {
                State::Awake
            } else {
                State::Asleep
            }
        }
        Trn::Tendon(t) => tendon(m, d, t),
        Trn::Site { site, refsite } => {
            let s1 = body(d, m.sites[site].body);
            let Some(r) = refsite else { return s1 };
            let s2 = body(d, m.sites[r].body);
            if s1 == State::Awake || s2 == State::Awake {
                State::Awake
            } else if s1 == State::Asleep || s2 == State::Asleep {
                State::Asleep
            } else {
                State::Static
            }
        }
        Trn::Body(b) => body(d, b),
        Trn::So3Joint(j) => body(d, m.joints[j].body),
        Trn::So3Site { site, refsite } => {
            let (s1, s2) = (body(d, m.sites[site].body), body(d, m.sites[refsite].body));
            if s1 == State::Awake || s2 == State::Awake {
                State::Awake
            } else {
                State::Asleep
            }
        }
    }
}

/// A kinematic subtree's (`subtreeSleepState`): a moving root's own, else
/// the most awake of its bodies.
fn subtree(m: &Model, d: &Data, i: usize) -> State {
    if d.body_awake[i] != State::Static {
        return d.body_awake[i];
    }
    let mut state = State::Static;
    for b in i + 1..m.bodies.len() {
        let mut p = b;
        while p > i {
            p = m.bodies[p].parent;
        }
        if p != i {
            break;
        }
        match d.body_awake[b] {
            State::Awake => return State::Awake,
            State::Asleep => state = State::Asleep,
            State::Static => {}
        }
    }
    state
}

/// A sensor's (`sensorSleepState`): awake if its object or its
/// reference is; sensors of nothing in particular are always awake.
pub fn sensor(m: &Model, d: &Data, s: &Sensor) -> State {
    let obj = |o: &Obj| -> State {
        match *o {
            Obj::Body(b) | Obj::XBody(b) => body(d, b),
            Obj::Geom(g) => body(d, m.geoms[g].body),
            Obj::Site(k) => body(d, m.sites[k].body),
            Obj::Camera(c) => body(d, m.cameras[c].body),
        }
    };
    let contact_obj = |c: &Option<ContactObj>| -> Option<State> {
        c.map(|c| match c {
            ContactObj::Geom(g) => body(d, m.geoms[g].body),
            ContactObj::Body(b) => body(d, b),
            ContactObj::Subtree(b) => subtree(m, d, b),
            ContactObj::Site(_) => State::Awake,
        })
    };
    let (s_obj, s_ref): (Option<State>, Option<State>) = match &s.ty {
        SensorType::JointPos(j)
        | SensorType::JointVel(j)
        | SensorType::BallQuat(j)
        | SensorType::BallAngVel(j)
        | SensorType::JointActuatorFrc(j)
        | SensorType::JointLimitPos(j)
        | SensorType::JointLimitVel(j)
        | SensorType::JointLimitFrc(j) => (Some(body(d, m.joints[*j].body)), None),
        SensorType::ActuatorPos(a) | SensorType::ActuatorVel(a) | SensorType::ActuatorFrc(a) => {
            (Some(actuator(m, d, *a)), None)
        }
        SensorType::TendonPos(t)
        | SensorType::TendonVel(t)
        | SensorType::TendonActuatorFrc(t)
        | SensorType::TendonLimitPos(t)
        | SensorType::TendonLimitVel(t)
        | SensorType::TendonLimitFrc(t) => (Some(tendon(m, d, *t)), None),
        SensorType::FramePos(o)
        | SensorType::FrameQuat(o)
        | SensorType::FrameAxis(o, _)
        | SensorType::FrameLinVel(o)
        | SensorType::FrameAngVel(o)
        | SensorType::FrameLinAcc(o)
        | SensorType::FrameAngAcc(o) => (Some(obj(o)), s.reference.as_ref().map(obj)),
        SensorType::SubtreeCom(b) | SensorType::SubtreeLinVel(b) | SensorType::SubtreeAngMom(b) => {
            (Some(body(d, *b)), None)
        }
        SensorType::Gyro(k)
        | SensorType::Velocimeter(k)
        | SensorType::Accelerometer(k)
        | SensorType::Force(k)
        | SensorType::Torque(k)
        | SensorType::Touch(k)
        | SensorType::Magnetometer(k) => (Some(body(d, m.sites[*k].body)), None),
        SensorType::GeomDist(a, b, _)
        | SensorType::GeomNormal(a, b, _)
        | SensorType::GeomFromTo(a, b, _) => {
            let side = |o: &DistObj| match *o {
                DistObj::Geom(g) => body(d, m.geoms[g].body),
                DistObj::Site(k) => body(d, m.sites[k].body),
            };
            (a.first().map(side), b.first().map(side))
        }
        SensorType::Contact { obj1, obj2, .. } => {
            if matches!(obj1, Some(ContactObj::Site(_)))
                || matches!(obj2, Some(ContactObj::Site(_)))
            {
                return State::Awake;
            }
            (contact_obj(obj1), contact_obj(obj2))
        }
        // The body's own state stands for its subtree's when it has mass.
        SensorType::InsideSite(o, k, _) => {
            let s = match *o {
                Obj::XBody(b) => subtree(m, d, b),
                Obj::Body(b)
                    if b > 0 && m.bodies[b].mass < MINVAL && m.bodies[b].subtreemass >= MINVAL =>
                {
                    subtree(m, d, b)
                }
                _ => obj(o),
            };
            (Some(s), Some(body(d, m.sites[*k].body)))
        }
        _ => return State::Awake,
    };
    match (s_obj, s_ref) {
        (None, None) => State::Awake,
        (Some(x), None) | (None, Some(x)) => {
            if x == State::Asleep {
                State::Asleep
            } else {
                State::Awake
            }
        }
        (Some(a), Some(b)) => {
            if a == State::Awake || b == State::Awake {
                State::Awake
            } else {
                State::Asleep
            }
        }
    }
}
