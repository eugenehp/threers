//! MuJoCo's collision detection (`engine_collision_*.c`): which geom pairs
//! may touch (filters, exclusions, explicit pairs), MuJoCo's own primitive
//! colliders — plane, sphere, capsule, cylinder and box pairs, as it
//! writes them — and GJK/EPA on support functions for every other convex
//! pair. Each contact takes its parameters as `mj_contactParam` mixes them.

use super::constraint::Contact;
use super::gjk::{self, Obj};
use super::math::*;
use super::model::*;
use super::nonconvex;
use super::speculative::Sweep;
use super::Data;
use threers::loaders::robot::{FrictionMix, SoftnessMix};

/// A contact before its parameters: what a collider finds.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pre {
    pub(super) dist: f64,
    pub(super) pos: V3,
    pub(super) normal: V3,
    pub(super) tangent: V3,
}

/// Find every contact at the current positions (`mj_collision`), in
/// MuJoCo's order: body pairs by signature, each pair's geoms in order,
/// explicit `<pair>`s merged in by their bodies' signature.
pub fn collide(m: &Model, d: &mut Data) {
    d.contacts.clear();
    if !m.opt.constraint || !m.opt.contact || m.bodies.len() < 2 {
        return;
    }
    let nb = m.bodies.len();
    // Each body's geoms (contiguous, in order).
    let mut geomadr = vec![usize::MAX; nb];
    let mut geomnum = vec![0usize; nb];
    for (g, geom) in m.geoms.iter().enumerate() {
        if geomadr[geom.body] == usize::MAX {
            geomadr[geom.body] = g;
        }
        geomnum[geom.body] += 1;
    }
    // Explicit pairs, by their bodies' signature (`pair_signature`), the
    // lower body's geom first.
    let mut pairs: Vec<(usize, usize, usize, usize)> = m
        .pairs
        .iter()
        .enumerate()
        .map(|(ip, p)| {
            let (mut g1, mut g2) = (p.geom1, p.geom2);
            if m.geoms[g1].body > m.geoms[g2].body {
                std::mem::swap(&mut g1, &mut g2);
            }
            ((m.geoms[g1].body << 16) + m.geoms[g2].body, g1, g2, ip)
        })
        .collect();
    pairs.sort_by_key(|p| p.0);
    let sweeps = super::speculative::sweeps(m, d);
    let explicit = |d: &mut Data, &(_, g1, g2, ip): &(usize, usize, usize, usize)| {
        let p = &m.pairs[ip];
        // Explicit pairs where neither side is awake are skipped.
        if m.opt.sleep
            && d.body_awake[m.geoms[g1].body] != super::sleep::State::Awake
            && d.body_awake[m.geoms[g2].body] != super::sleep::State::Awake
        {
            return;
        }
        let margin = if m.opt.override_contacts {
            m.opt.o_margin
        } else {
            p.margin
        };
        if sphere_filter(m, d, &sweeps, g1, g2, margin + p.gap) {
            narrow(m, d, &sweeps, g1, g2, Some(ip));
        }
    };
    let range = |b: usize| {
        if geomnum[b] == 0 {
            0..0
        } else {
            geomadr[b]..geomadr[b] + geomnum[b]
        }
    };
    let found = super::broadphase::pairs(m, d, &sweeps, &range);
    let mut pairadr = 0;
    for &(b1, b2) in found.iter().filter(|p| p.0 < nb) {
        let signature = (b1 << 16) + b2;
        let start = pairadr;
        let mut merged = false;
        while pairadr < pairs.len() && pairs[pairadr].0 <= signature {
            merged = pairs[pairadr].0 == signature;
            explicit(d, &pairs[pairadr]);
            pairadr += 1;
        }
        // The body against a flex.
        if b2 >= nb {
            body_flex(m, d, b1, b2 - nb, geomadr[b1], geomnum[b1]);
            continue;
        }
        if !body_pair_ok(m, b1, b2) {
            continue;
        }
        // Sleepers collide with neither each other nor the world.
        if super::sleep::filtering(m, d) {
            let asleep = |b: usize| d.body_awake[b] == super::sleep::State::Asleep;
            let (w1, w2) = (m.bodies[b1].weldid, m.bodies[b2].weldid);
            if (asleep(b1) && asleep(b2)) || (asleep(b1) && w2 == 0) || (asleep(b2) && w1 == 0) {
                continue;
            }
        }
        // A body's one geom, or its one that collides (`singleBodyGeom`).
        let single = |b: usize| {
            if geomnum[b] == 1 {
                return true;
            }
            m.opt.midphase && m.body_bvh[b].nodeid.len() == 1
        };
        let tree = m.opt.midphase
            && !(single(b1) && single(b2))
            && !super::speculative::bodies_fast(m, &sweeps, (b1, range(b1)), (b2, range(b2)));
        let geoms: Vec<(usize, usize)> = if tree {
            super::broadphase::tree_pairs(m, d, (b1, range(b1)), (b2, range(b2)))
        } else {
            range(b1)
                .flat_map(|g1| range(b2).map(move |g2| (g1, g2)))
                .collect()
        };
        let before = d.contacts.len();
        for (g1, g2) in geoms {
            if merged
                && pairs[start..pairadr]
                    .iter()
                    .any(|p| (p.1, p.2) == (g1, g2) || (p.1, p.2) == (g2, g1))
            {
                continue;
            }
            let (a, b) = (&m.geoms[g1], &m.geoms[g2]);
            if (a.contype & b.conaffinity) == 0 && (b.contype & a.conaffinity) == 0 {
                continue;
            }
            let margin = if m.opt.override_contacts {
                m.opt.o_margin
            } else {
                a.margin + b.margin
            };
            if !tree && !sphere_filter(m, d, &sweeps, g1, g2, margin + (a.gap + b.gap)) {
                continue;
            }
            narrow(m, d, &sweeps, g1, g2, None);
        }
        // In the pairs' order, each with its lower geom type first
        // (`sortTreePairs`).
        if tree {
            d.contacts[before..].sort_by_key(|c| c.geom);
        }
    }
    for p in &pairs[pairadr..] {
        explicit(d, p);
    }
    flex_flex(m, d, &found);
}

/// `mj_assignMargin`.
fn assign_margin(m: &Model, x: f64) -> f64 {
    if m.opt.override_contacts {
        m.opt.o_margin
    } else {
        x
    }
}

/// A body's geoms against a flex (`mj_collideTree`'s body : flex): planes
/// of a static body against every vertex, other geoms against every
/// element their bounding sphere reaches; the contacts then sorted by geom
/// and element or vertex, as MuJoCo sorts them.
fn body_flex(m: &Model, d: &mut Data, b: usize, fi: usize, geomadr: usize, geomnum: usize) {
    let f = &m.flexes[fi];
    let bb = &m.bodies[b];
    let can = |ct1: u32, ca1: u32| (ct1 & f.conaffinity) != 0 || (f.contype & ca1) != 0;
    if !can(bb.contype, bb.conaffinity) {
        return;
    }
    // Sleep (`mj_broadphase`): the world or a static plane's body meets a
    // flex unless the flex sleeps; any other body only when it or the
    // flex is awake.
    if super::sleep::filtering(m, d) {
        use super::sleep::State;
        let fstate = super::sleep::flex(m, d, fi);
        let always = (b == 0 && geomnum > 0)
            || (m.bodies[m.bodies[b].weldid].dofnum == 0
                && (geomadr..geomadr + geomnum).any(|g| m.geoms[g].ty == GeomType::Plane));
        let body_awake = d.body_awake[b] == State::Awake && m.body_treeid[b].is_some();
        let keep = if always {
            fstate != State::Asleep || body_awake
        } else {
            fstate == State::Awake || body_awake
        };
        if !keep {
            return;
        }
    }
    // The flex's contacts with still geoms, if it is IPC's, are the step's.
    let ipc = |g: usize| super::ccd::owns_flex_geom(m, fi, g);
    let before = d.contacts.len();
    if m.bodies[m.bodies[b].weldid].dofnum == 0 {
        for g in geomadr..geomadr + geomnum {
            if m.geoms[g].ty == GeomType::Plane
                && can(m.geoms[g].contype, m.geoms[g].conaffinity)
                && !ipc(g)
            {
                plane_flex(m, d, g, fi);
            }
        }
    }
    // SDF geoms against a cloth (`mj_collideSdfFlex`).
    for g in geomadr..geomadr + geomnum {
        if m.geoms[g].ty == GeomType::Sdf
            && can(m.geoms[g].contype, m.geoms[g].conaffinity)
            && !ipc(g)
        {
            sdf_flex(m, d, g, fi);
        }
    }
    // Down the body's and the flex's hierarchies together (`mj_collideTree`),
    // each geom leaf against each element leaf it reaches.
    let bvh1 = &m.body_bvh[b];
    let bvh2 = &f.bvh;
    // Without the midphase or a hierarchy, every geom against every element,
    // by the geom's bounding sphere alone (`mjc_SubGeomElem`).
    let tree = m.opt.midphase && !bvh1.nodeid.is_empty() && !bvh2.nodeid.is_empty();
    let reach = |g: usize| {
        assign_margin(m, m.geoms[g].margin + f.exact.margin) + (m.geoms[g].gap + f.exact.gap)
    };
    let mut leaves: Vec<(usize, usize)> = Vec::new();
    if !tree {
        for g in geomadr..geomadr + geomnum {
            for e in (0..f.elem.len() / (f.dim + 1)).filter(|&e| f.elem_active(e)) {
                if sphere_reaches_box(
                    d.geom_xpos[g],
                    m.geoms[g].rbound + reach(g),
                    &d.flexelem_aabb[fi][e],
                ) {
                    leaves.push((g, e));
                }
            }
        }
    } else {
        let box2 = &d.flex_bvh[fi];
        // The margin between nodes above the leaves (`mid_margin`).
        let most = |f: fn(&Geom) -> f64| {
            (geomadr..geomadr + geomnum)
                .map(|g| f(&m.geoms[g]))
                .fold(0.0, f64::max)
        };
        let mid_margin = if m.opt.override_contacts {
            m.opt.o_margin + most(|g| g.gap) + f.exact.gap
        } else {
            most(|g| g.margin + g.gap) + f.exact.margin + f.exact.gap
        };
        let mut cache: Option<super::broadphase::ObbFrame> = None;
        let mut stack = vec![(0usize, 0usize)];
        while let Some((n1, n2)) = stack.pop() {
            let leaf1 = bvh1.child[n1] == [-1, -1];
            let leaf2 = bvh2.child[n2] == [-1, -1];
            if leaf1 && leaf2 {
                let g = bvh1.nodeid[n1] as usize;
                let e = bvh2.nodeid[n2] as usize;
                if sphere_reaches_box(d.geom_xpos[g], m.geoms[g].rbound + reach(g), &box2[n2])
                    && super::broadphase::obb_aabb(
                        &super::sdf::geom_aabb(m, g),
                        (d.geom_xpos[g], &d.geom_xmat[g]),
                        &box2[n2],
                        reach(g),
                    )
                {
                    leaves.push((g, e));
                }
                continue;
            }
            let frame = cache.get_or_insert_with(|| {
                super::broadphase::ObbFrame::new((d.xipos[b], &d.ximat[b]), None)
            });
            if !frame.overlap(&bvh1.aabb[n1], &box2[n2], mid_margin) {
                continue;
            }
            let a = &bvh1.aabb[n1];
            let c = &box2[n2];
            if !leaf1 && leaf2 {
                for k in 0..2 {
                    if bvh1.child[n1][k] != -1 {
                        stack.push((bvh1.child[n1][k] as usize, n2));
                    }
                }
            } else if leaf1 && !leaf2 {
                for k in 0..2 {
                    if bvh2.child[n2][k] != -1 {
                        stack.push((n1, bvh2.child[n2][k] as usize));
                    }
                }
            } else {
                // The larger "surface" first, as MuJoCo measures it (each
                // half-size less its centre).
                let (x1, y1, z1) = (a[3] - a[0], a[4] - a[1], a[5] - a[2]);
                let (x2, y2, z2) = (c[3] - c[0], c[4] - c[1], c[5] - c[2]);
                let s1 = x1 * y1 + y1 * z1 + z1 * x1;
                let s2 = x2 * y2 + y2 * z2 + z2 * x2;
                if s1 > s2 {
                    for k in 0..2 {
                        if bvh1.child[n1][k] != -1 {
                            stack.push((bvh1.child[n1][k] as usize, n2));
                        }
                    }
                } else {
                    for k in 0..2 {
                        if bvh2.child[n2][k] != -1 {
                            stack.push((n1, bvh2.child[n2][k] as usize));
                        }
                    }
                }
            }
        }
    }
    {
        // The element pairs' precontacts, deduplicated below.
        let mut elems: Vec<ElemPair> = Vec::new();
        let reducible = f.rigid || f.order > 0;
        let mut ngroup: i64 = 0;
        for (g, e) in leaves {
            let geom = &m.geoms[g];
            if !can(geom.contype, geom.conaffinity)
                || matches!(geom.ty, GeomType::Plane | GeomType::Sdf)
                || ipc(g)
            {
                continue;
            }
            if geom.ty == GeomType::HField {
                // One pair per prism of the field under the element
                // (`pushHFieldPrisms`); two or more are a filter group of
                // their own, unless the flex's contacts are filtered by
                // geom.
                if let Some((runs, nc, tol2)) = geom_elem_hfield(m, d, g, fi, e) {
                    let mut grp = -1;
                    if !reducible && runs.len() >= 2 {
                        grp = ngroup;
                        ngroup += 1;
                    }
                    for (prism, con, _) in runs {
                        if !con.is_empty() {
                            elems.push(ElemPair {
                                grp,
                                g,
                                e,
                                sub: i64::from(prism),
                                con,
                                hf: Some((nc, tol2)),
                            });
                        }
                    }
                }
            } else {
                let con = geom_elem(m, d, g, fi, e);
                if !con.is_empty() {
                    elems.push(ElemPair {
                        grp: -1,
                        g,
                        e,
                        sub: -1,
                        con,
                        hf: None,
                    });
                }
            }
        }
        // In the pairs' order (`sortTreePairs`: filter group, geom, element,
        // prism), each geom's precontacts against the flex's elements are
        // deduplicated across adjacent elements (`dedupFlexPreContacts`)
        // and the normals against a cloth of cylinders and ellipsoids
        // fixed; then each height-field filter group's contacts are merged
        // across its prisms and cut to `MAXCONPAIR` (`filterPreContacts`),
        // and the contacts made, pair by pair.
        elems.sort_by_key(|x| (x.grp, x.g, x.e, x.sub));
        let mut geoms: Vec<usize> = elems.iter().map(|x| x.g).collect();
        geoms.sort_unstable();
        geoms.dedup();
        for &g in &geoms {
            let mut run: Vec<super::collision_flex::ElemPre> = Vec::new();
            for (k, x) in elems.iter().enumerate() {
                if x.g == g {
                    for p in &x.con {
                        run.push(super::collision_flex::ElemPre {
                            e0: x.e,
                            e1: None,
                            sub_g: x.sub,
                            tag: k,
                            pre: *p,
                        });
                    }
                }
            }
            super::collision_flex::dedup(m, d, Some(g), fi, None, &mut run);
            let fix = m.opt.nativeccd
                && f.dim == 2
                && matches!(m.geoms[g].ty, GeomType::Cylinder | GeomType::Ellipsoid);
            for x in elems.iter_mut().filter(|x| x.g == g) {
                x.con.clear();
            }
            for mut it in run {
                if fix {
                    fix_normal(m, d, &mut it.pre, Some(g), None);
                }
                elems[it.tag].con.push(it.pre);
            }
        }
        let mut i = 0;
        while i < elems.len() {
            // One element's prisms: a group of their own, or a run of the
            // geom's group.
            let mut j = i + 1;
            if elems[i].hf.is_some() {
                while j < elems.len()
                    && elems[j].hf.is_some()
                    && elems[j].g == elems[i].g
                    && elems[j].e == elems[i].e
                {
                    j += 1;
                }
            }
            if let (Some((nc, tol2)), true) = (elems[i].hf, reducible || elems[i].grp >= 0) {
                let mut runs: Vec<(i32, Vec<Pre>, bool)> = elems[i..j]
                    .iter_mut()
                    .map(|x| (x.sub as i32, std::mem::take(&mut x.con), false))
                    .collect();
                let mut count: usize = runs.iter().map(|r| r.1.len()).sum();
                if count > 1 {
                    count = hfield_dedupe(&mut runs, nc, tol2);
                }
                if !reducible && count > gjk::MAXCONPAIR {
                    let lens: Vec<usize> = runs.iter().map(|r| r.1.len()).collect();
                    let all: Vec<Pre> = runs.iter().flat_map(|r| r.1.iter().copied()).collect();
                    let keep = hfield_cap_select(&all);
                    let mut at = 0;
                    for (r, len) in runs.iter_mut().zip(lens) {
                        let mut k = at;
                        r.1.retain(|_| {
                            k += 1;
                            keep[k - 1]
                        });
                        at += len;
                    }
                }
                for (x, r) in elems[i..j].iter_mut().zip(runs) {
                    x.con = r.1;
                }
            }
            for x in &elems[i..j] {
                let margin = assign_margin(m, m.geoms[x.g].margin + f.exact.margin);
                for p in &x.con {
                    push_flex_contact(m, d, x.g, fi, *p, margin, Some(x.e), None);
                }
            }
            i = j;
        }
    }
    // The pairs in `pairCompare`'s order: by filter group (one per geom
    // for a flex whose contacts are reduced, a rigid or interpolated one:
    // `flexReducible`), then plane and SDF pairs before element pairs, then
    // by geom and element; the element pairs of any other flex are in
    // that order already. Each group is then cut to `MAXCONPAIR`.
    let mut added: Vec<Contact> = d.contacts.drain(before..).collect();
    let reducible = f.rigid || f.order > 0;
    let whole = |c: &Contact| matches!(m.geoms[c.geom[0]].ty, GeomType::Plane | GeomType::Sdf);
    let key = |c: &Contact| {
        let w = whole(c);
        (
            if reducible { c.geom[0] } else { 0 },
            !w,
            if w || reducible { c.geom[0] } else { 0 },
            if w || !reducible {
                0
            } else {
                c.elem[1].unwrap_or(0)
            },
        )
    };
    added.sort_by_key(key);
    if reducible {
        let mut i = 0;
        while i < added.len() {
            let g = added[i].geom[0];
            let mut j = i;
            while j < added.len() && added[j].geom[0] == g {
                j += 1;
            }
            let mut group: Vec<Contact> = added[i..j].to_vec();
            filter_flex_contacts(&mut group);
            d.contacts.extend(group);
            i = j;
        }
    } else {
        d.contacts.extend(added);
    }
}

/// `filterPreContacts`: a filter group's contacts past `MAXCONPAIR` cut
/// down to that many: the deepest, then again and again the one farthest
/// from those kept; the kept ones stay in their order.
fn filter_flex_contacts(c: &mut Vec<Contact>) {
    let n = c.len();
    if n <= MAXCONPAIR {
        return;
    }
    let mut selected = vec![false; n];
    let mut min_dist = vec![1e10; n];
    let mut best = None;
    let mut bestdist = -1e10;
    for i in 0..n {
        if -c[i].dist > bestdist {
            bestdist = -c[i].dist;
            best = Some(i);
        }
    }
    let mut nselected = 0;
    while nselected < MAXCONPAIR {
        let Some(b) = best else { break };
        selected[b] = true;
        let bp = c[b].pos;
        let mut nextbest: Option<usize> = None;
        let mut nextbestdist = -1.0;
        for i in 0..n {
            if selected[i] {
                continue;
            }
            let dx = c[i].pos[0] - bp[0];
            let dy = c[i].pos[1] - bp[1];
            let dz = c[i].pos[2] - bp[2];
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 < min_dist[i] {
                min_dist[i] = d2;
            }
            if min_dist[i] > nextbestdist {
                nextbestdist = min_dist[i];
                nextbest = Some(i);
            }
        }
        nselected += 1;
        best = nextbest;
    }
    let mut k = 0;
    c.retain(|_| {
        k += 1;
        selected[k - 1]
    });
}

/// `filterSphereBox` passed: a sphere reaches a box.
fn sphere_reaches_box(s: V3, bound: f64, aabb: &[f64; 6]) -> bool {
    !(s[0] + bound < aabb[0] - aabb[3]
        || s[1] + bound < aabb[1] - aabb[4]
        || s[2] + bound < aabb[2] - aabb[5]
        || s[0] - bound > aabb[0] + aabb[3]
        || s[1] - bound > aabb[1] + aabb[4]
        || s[2] - bound > aabb[2] + aabb[5])
}

/// `filterBox`: two boxes apart by more than `margin`.
fn boxes_apart(a1: &[f64; 6], a2: &[f64; 6], margin: f64) -> bool {
    a1[0] + a1[3] + margin < a2[0] - a2[3]
        || a1[1] + a1[4] + margin < a2[1] - a2[4]
        || a1[2] + a1[5] + margin < a2[2] - a2[5]
        || a2[0] + a2[3] + margin < a1[0] - a1[3]
        || a2[1] + a2[4] + margin < a1[1] - a1[4]
        || a2[2] + a2[5] + margin < a1[2] - a1[5]
}

/// One side's contact parameters: a geom's or a flex's.
pub(super) struct Side {
    priority: i32,
    condim: usize,
    sol: Sol,
    friction: [f64; 3],
    adhesion: f64,
}

impl Side {
    pub(super) fn geom(g: &Geom) -> Self {
        Self {
            priority: g.priority,
            condim: g.condim,
            sol: g.sol,
            friction: g.friction,
            adhesion: g.adhesion,
        }
    }

    fn flex(f: &super::flex::Flex) -> Self {
        let ex = &f.exact;
        Self {
            priority: f.priority,
            condim: f.condim,
            sol: Sol {
                solref: ex.solref,
                solimp: ex.solimp,
            },
            friction: ex.friction,
            // A particle's cohesion: its stress over its cross-section
            // (`flexContactAdhesion`); none for other flexes.
            adhesion: if f.dim == 0 {
                ex.adhesion * std::f64::consts::PI * f.radius * f.radius
            } else {
                0.0
            },
        }
    }
}

/// Two geoms' friction mixed by the `fricmix` rule (`mj_mixFriction`).
fn mix_friction(a: V3, b: V3, rule: FrictionMix) -> V3 {
    [0, 1, 2].map(|i| match rule {
        FrictionMix::Max => a[i].max(b[i]),
        FrictionMix::Geometric => {
            let f1 = if a[i] > 0.0 { a[i] } else { 0.0 };
            let f2 = if b[i] > 0.0 { b[i] } else { 0.0 };
            (f1 * f2).sqrt()
        }
        FrictionMix::Min => a[i].min(b[i]),
    })
}

/// Two `solref`s mixed by the `solmix` rule (`mj_mixSolRef`).
fn mix_solref(a: [f64; 2], b: [f64; 2], rule: SoftnessMix) -> [f64; 2] {
    let ([r10, r11], [r20, r21]) = (a, b);
    if rule == SoftnessMix::Series {
        let (std1, std2) = (r10 > 0.0 && r11 > 0.0, r20 > 0.0 && r21 > 0.0);
        let (dir1, dir2) = (r10 <= 0.0 && r11 <= 0.0, r20 <= 0.0 && r21 <= 0.0);
        // Malformed, mixed-sign inputs fall through to the average's rule.
        if (std1 || dir1) && (std2 || dir2) {
            // Pure dampers: no stiffness on a side.
            let (k1_zero, k2_zero) = (dir1 && r10 == 0.0, dir2 && r20 == 0.0);
            if k1_zero || k2_zero {
                let b = if k1_zero && k2_zero {
                    let (b1, b2) = (-r11, -r21);
                    if b1 > 0.0 && b2 > 0.0 {
                        let (lo, hi) = (b1.min(b2), b1.max(b2));
                        2.0 * lo / (1.0 + lo / hi)
                    } else {
                        0.0
                    }
                } else if k1_zero {
                    -r11
                } else {
                    -r21
                };
                return [0.0, if b > 0.0 { -b } else { 0.0 }];
            }
            // Stiffness on both: `s = 1/√k`, `z` the damping ratio.
            let s1 = if std1 { r10 * r11 } else { 1.0 / (-r10).sqrt() };
            let s2 = if std2 { r20 * r21 } else { 1.0 / (-r20).sqrt() };
            let z1 = if std1 { r11 } else { -r11 * s1 / 2.0 };
            let z2 = if std2 { r21 } else { -r21 * s2 / 2.0 };
            let smax = s1.max(s2);
            if smax > 0.0 {
                let (u1, u2) = (s1 / smax, s2 / smax);
                let (c1, c2) = (u1 * u1, u2 * u2);
                let csum = c1 + c2;
                let zeta = (c1 * z1 + c2 * z2) / csum;
                let s = smax * (csum / 2.0).sqrt();
                // Two standard inputs stay standard, for `refsafe`.
                if std1 && std2 {
                    return [s / zeta, zeta];
                }
                let inv_s = 1.0 / s;
                let b = 2.0 * inv_s * zeta;
                return [-(inv_s * inv_s), if b > 0.0 { -b } else { 0.0 }];
            }
        }
    }
    if r10 > 0.0 && r20 > 0.0 {
        [(r10 + r20) / 2.0, (r11 + r21) / 2.0]
    } else {
        [r10.min(r20), r11.min(r21)]
    }
}

/// Two `solimp`s mixed by the `solmix` rule (`mj_mixSolImp`).
fn mix_solimp(a: [f64; 5], b: [f64; 5], rule: SoftnessMix) -> [f64; 5] {
    [0, 1, 2, 3, 4].map(|i| {
        if rule == SoftnessMix::Series && i < 2 {
            // The harmonic mean: the compliances averaged.
            if a[i] > 0.0 && b[i] > 0.0 {
                let (lo, hi) = (a[i].min(b[i]), a[i].max(b[i]));
                2.0 * lo / (1.0 + lo / hi)
            } else {
                0.0
            }
        } else {
            (a[i] + b[i]) / 2.0
        }
    })
}

/// MuJoCo's `mj_contactParam`: the higher priority's parameters, or —
/// equal — the larger condim, friction and softness mixed by the model's
/// rules, adhesion summed.
pub(super) fn contact_param_sides(m: &Model, a: &Side, b: &Side) -> (usize, [f64; 5], Sol, f64) {
    let (condim, fr, sol, adhesion) = if a.priority > b.priority {
        (a.condim, a.friction, a.sol, a.adhesion)
    } else if a.priority < b.priority {
        (b.condim, b.friction, b.sol, b.adhesion)
    } else {
        (
            a.condim.max(b.condim),
            mix_friction(a.friction, b.friction, m.opt.fricmix),
            Sol {
                solref: mix_solref(a.sol.solref, b.sol.solref, m.opt.solmix),
                solimp: mix_solimp(a.sol.solimp, b.sol.solimp, m.opt.solmix),
            },
            a.adhesion + b.adhesion,
        )
    };
    (condim, [fr[0], fr[0], fr[1], fr[2], fr[2]], sol, adhesion)
}

/// A contact's relative surface velocity in its frame: along the two
/// tangents, and about the normal (`mj_setContact`).
fn contact_surfacevel(m: &Model, d: &Data, geom: [usize; 2], pos: V3, frame: &[f64; 9]) -> V3 {
    let (mut svel, mut sang) = ([0.0; 3], [0.0; 3]);
    let mut active = false;
    for (side, sgn) in [-1.0, 1.0].into_iter().enumerate() {
        let g = geom[side];
        if g == usize::MAX || m.geoms[g].surfacevel.iter().all(|x| *x == 0.0) {
            continue;
        }
        active = true;
        // `mj_geomSurfaceVelocity`, at the contact.
        let sv = &m.geoms[g].surfacevel;
        let ww = mat_vec(&d.geom_xmat[g], [sv[3], sv[4], sv[5]]);
        let vw = add(
            mat_vec(&d.geom_xmat[g], [sv[0], sv[1], sv[2]]),
            cross(ww, sub(pos, d.geom_xpos[g])),
        );
        for k in 0..3 {
            svel[k] += vw[k] * sgn;
            sang[k] += ww[k] * sgn;
        }
    }
    if !active {
        return [0.0; 3];
    }
    let row = |r: usize| [frame[3 * r], frame[3 * r + 1], frame[3 * r + 2]];
    [dot(row(1), svel), dot(row(2), svel), dot(row(0), sang)]
}

/// `mj_contactParam` between a geom and a flex.
fn contact_param_flex(m: &Model, g: &Geom, f: &super::flex::Flex) -> (usize, [f64; 5], Sol, f64) {
    contact_param_sides(m, &Side::geom(g), &Side::flex(f))
}

/// `ipc_pairFriction`: what rubs between a flex and a geom or another flex;
/// nothing where their contact would have no friction.
pub fn ipc_friction(m: &Model, g: Option<usize>, f1: usize, f2: usize) -> f64 {
    let (a, b) = (&m.flexes[f1], &m.flexes[f2]);
    let (condim, friction, ..) = match g {
        Some(g) => contact_param_flex(m, &m.geoms[g], a),
        None => contact_param_sides(m, &Side::flex(a), &Side::flex(b)),
    };
    if condim >= 3 {
        friction[0]
    } else {
        0.0
    }
}

/// A contact with a flex on the second side (`mj_setContact`).
#[allow(clippy::too_many_arguments)]
fn push_flex_contact(
    m: &Model,
    d: &mut Data,
    g: usize,
    fi: usize,
    pre: Pre,
    margin: f64,
    elem: Option<usize>,
    vert: Option<usize>,
) {
    let (condim, friction, sol, adhesion) = contact_param_flex(m, &m.geoms[g], &m.flexes[fi]);
    let mut frame = [0.0; 9];
    frame[..3].copy_from_slice(&pre.normal);
    frame[3..6].copy_from_slice(&pre.tangent);
    make_frame(&mut frame);
    let (solref, solimp, friction) = if m.opt.override_contacts {
        (m.opt.o_sol.solref, m.opt.o_sol.solimp, m.opt.o_friction)
    } else {
        (sol.solref, sol.solimp, friction)
    };
    let surfacevel = contact_surfacevel(m, d, [g, usize::MAX], pre.pos, &frame);
    d.contacts.push(Contact {
        dist: pre.dist,
        pos: pre.pos,
        frame,
        includemargin: margin,
        friction: friction.map(|f| f.max(1e-5)),
        solref,
        solreffriction: [0.0; 2],
        solimp,
        mu: 0.0,
        dim: if adhesion != 0.0 && pre.dist >= margin {
            1
        } else {
            condim
        },
        geom: [g, usize::MAX],
        surfacevel,
        exclude: (pre.dist >= margin && adhesion == 0.0) as u8,
        efc_address: None,
        adhesion,
        flex: [None, Some(fi)],
        elem: [None, elem],
        vert: [None, vert],
    });
}

/// An SDF geom against a flex (`mjc_FlexSDF`, given the margin and the gap).
fn sdf_flex(m: &Model, d: &mut Data, g: usize, fi: usize) {
    let f = &m.flexes[fi];
    let margin = assign_margin(m, m.geoms[g].margin + f.exact.margin);
    let gap = m.geoms[g].gap + f.exact.gap;
    for (c, e) in super::sdf::flex_sdf(m, d, g, fi, margin + gap) {
        let pre = Pre {
            dist: c.dist,
            pos: c.pos,
            normal: c.normal,
            tangent: [0.0; 3],
        };
        push_flex_contact(m, d, g, fi, pre, margin, Some(e), None);
    }
}

/// What a contact touches on each side.
struct Ids {
    geom: [usize; 2],
    flex: [Option<usize>; 2],
    elem: [Option<usize>; 2],
    vert: [Option<usize>; 2],
}

/// A contact between flexes (`mj_setContact`).
fn push_ff_contact(
    m: &Model,
    d: &mut Data,
    pre: Pre,
    margin: f64,
    params: (usize, [f64; 5], Sol, f64),
    ids: Ids,
) {
    let (condim, friction, sol, adhesion) = params;
    let mut frame = [0.0; 9];
    frame[..3].copy_from_slice(&pre.normal);
    frame[3..6].copy_from_slice(&pre.tangent);
    make_frame(&mut frame);
    let (solref, solimp, friction) = if m.opt.override_contacts {
        (m.opt.o_sol.solref, m.opt.o_sol.solimp, m.opt.o_friction)
    } else {
        (sol.solref, sol.solimp, friction)
    };
    let surfacevel = contact_surfacevel(m, d, ids.geom, pre.pos, &frame);
    d.contacts.push(Contact {
        dist: pre.dist,
        pos: pre.pos,
        frame,
        includemargin: margin,
        friction: friction.map(|f| f.max(1e-5)),
        solref,
        solreffriction: [0.0; 2],
        solimp,
        mu: 0.0,
        dim: if adhesion != 0.0 && pre.dist >= margin {
            1
        } else {
            condim
        },
        geom: ids.geom,
        surfacevel,
        exclude: (pre.dist >= margin && adhesion == 0.0) as u8,
        efc_address: None,
        adhesion,
        flex: ids.flex,
        elem: ids.elem,
        vert: ids.vert,
    });
}

/// The range of grid cells holding vertex `v` of an interpolated flex,
/// along each axis (`mjc_vertCellRange`): a vertex on an inner cell plane
/// belongs to the cells on both sides, one in an empty cell to the active
/// cell that carries it.
pub(super) fn vert_cell_range(f: &super::flex::Flex, v: usize) -> ([i64; 3], [i64; 3]) {
    let coord = f.vert0[v];
    let cn = [
        f.cellnum[0] as i64,
        f.cellnum[1] as i64,
        f.cellnum[2] as i64,
    ];
    let at = |i: usize, x: f64| (x.floor() as i64).min(cn[i] - 1).max(0);
    if let Some(&cell) = f.vertcell.get(v) {
        let cell = cell as i64;
        let c = [0, 1, 2].map(|i| at(i, coord[i] * cn[i] as f64));
        if cell != c[0] * cn[1] * cn[2] + c[1] * cn[2] + c[2] {
            let r = [cell / (cn[1] * cn[2]), (cell / cn[2]) % cn[1], cell % cn[2]];
            return (r, r);
        }
    }
    let (mut lo, mut hi) = ([0; 3], [0; 3]);
    for i in 0..3 {
        let u = coord[i] * cn[i] as f64;
        let eps = 1e-6 * cn[i] as f64;
        lo[i] = at(i, u - eps);
        hi[i] = at(i, u + eps);
    }
    (lo, hi)
}

/// Whether two elements of an interpolated flex are driven by a common
/// node (`mjc_elemSharedNode`): on a shell's cage, vertices bound to
/// triangles with a node in common; in a volume, vertices in the same or
/// in neighbouring cells. Never for a flex that is not interpolated.
fn elem_shared_node(f: &super::flex::Flex, e1: usize, e2: usize) -> bool {
    if f.order == 0 {
        return false;
    }
    let n = f.dim + 1;
    let (v1, v2) = (&f.elem[n * e1..n * (e1 + 1)], &f.elem[n * e2..n * (e2 + 1)]);
    if let Some(cage) = &f.cage {
        return v1.iter().any(|&a| {
            let n1 = &cage.vertnode[a];
            v2.iter()
                .any(|&b| n1[..3].iter().any(|i| cage.vertnode[b][..3].contains(i)))
        });
    }
    let r2: Vec<_> = v2.iter().map(|&v| vert_cell_range(f, v)).collect();
    v1.iter().any(|&v| {
        let (lo1, hi1) = vert_cell_range(f, v);
        r2.iter()
            .any(|(lo2, hi2)| (0..3).all(|i| lo2[i] - hi1[i] <= 1 && lo1[i] - hi2[i] <= 1))
    })
}

/// Two flex elements (`mjc_ElemElem`): segments as capsules, triangles and
/// tetrahedra analytically where MuJoCo does, anything else by GJK; no
/// margin within one flex.
fn collide_elems(m: &Model, d: &mut Data, f1: usize, e1: usize, f2: usize, e2: usize) {
    let (fa, fb) = (&m.flexes[f1], &m.flexes[f2]);
    let (mut margin, mut gap) = (
        assign_margin(m, fa.exact.margin + fb.exact.margin),
        fa.exact.gap + fb.exact.gap,
    );
    // Self-collisions take no margin or gap, but particles' do (no mesh
    // adjacency to keep apart).
    if f1 == f2 && fa.dim > 0 {
        margin = 0.0;
        gap = 0.0;
    }
    if boxes_apart(
        &d.flexelem_aabb[f1][e1],
        &d.flexelem_aabb[f2][e2],
        margin + gap,
    ) {
        return;
    }
    let (d1, d2) = (fa.dim, fb.dim);
    let v1 = &fa.elem[(d1 + 1) * e1..(d1 + 1) * (e1 + 1)];
    let v2 = &fb.elem[(d2 + 1) * e2..(d2 + 1) * (e2 + 1)];
    if fa.order == 0
        && fb.order == 0
        && v1
            .iter()
            .any(|&a| v2.iter().any(|&b| fa.vertbody[a] == fb.vertbody[b]))
    {
        return;
    }
    // An interpolated flex's vertices have no body: within one, elements
    // driven by a common node are skipped instead (`pushSelfElemElem`).
    if f1 == f2 && elem_shared_node(fa, e1, e2) {
        return;
    }
    let (x1, x2) = (&d.flexvert_xpos[f1], &d.flexvert_xpos[f2]);
    let mg = margin + gap;
    let reversed = |con: Vec<Pre>, flip: bool| -> Vec<Pre> {
        con.into_iter()
            .map(|mut c| {
                if flip {
                    c.normal = scl(c.normal, -1.0);
                }
                c
            })
            .collect()
    };
    // The analytic colliders; a degenerate triangle or tetrahedron goes to
    // the convex collider below.
    let analytic: Result<Vec<Pre>, ()> = match (d1, d2) {
        // Particles are spheres; with an element, the contact is the
        // sphere's, reversed when it comes second.
        (0, 0) => Ok(sphere_sphere(
            mg, x1[v1[0]], &IDENT, fa.radius, x2[v2[0]], &IDENT, fb.radius,
        )
        .into_iter()
        .collect()),
        (0, _) | (_, 0) => {
            let flip = d2 == 0;
            let (fs, s, fo, xo, vo) = if flip {
                (fb, x2[v2[0]], fa, x1, v1)
            } else {
                (fa, x1[v1[0]], fb, x2, v2)
            };
            let con = match fo.dim {
                1 => {
                    let (pos, mat, size) = edge_capsule(xo, vo, fo.radius);
                    Ok(sphere_capsule(
                        mg,
                        s,
                        &IDENT,
                        [fs.radius, 0.0, 0.0],
                        pos,
                        &mat,
                        size,
                    ))
                }
                2 => Ok(sphere_triangle(
                    mg, s, fs.radius, xo[vo[0]], xo[vo[1]], xo[vo[2]], fo.radius,
                )),
                _ => {
                    let v = [xo[vo[0]], xo[vo[1]], xo[vo[2]], xo[vo[3]]];
                    super::collision_flex::capsule_tetrahedron(mg, s, s, fs.radius, &v, fo.radius)
                }
            };
            con.map(|c| reversed(c.into_iter().collect(), flip))
        }
        (1, 1) => {
            let (p1, m1, s1) = edge_capsule(x1, v1, fa.radius);
            let (p2, m2, s2) = edge_capsule(x2, v2, fb.radius);
            match (
                super::rod::box_elem(m, d, f1, e1),
                super::rod::box_elem(m, d, f2, e2),
            ) {
                (Some(a), Some(b)) => Ok(box_box(mg, a.0, &a.1, a.2, b.0, &b.1, b.2)),
                (Some(a), None) => Ok(reversed(capsule_box(mg, p2, &m2, s2, a.0, &a.1, a.2), true)),
                (None, Some(b)) => Ok(capsule_box(mg, p1, &m1, s1, b.0, &b.1, b.2)),
                _ => Ok(capsule_capsule(mg, p1, &m1, s1, p2, &m2, s2)),
            }
        }
        // A segment, as a capsule, and a triangle or a tetrahedron; the
        // contact is the capsule's, reversed when it comes second.
        (1, 2) | (2, 1) | (1, 3) | (3, 1) => {
            let flip = d2 == 1;
            let (fr, xr, vr, ft, xt, vt, et) = if flip {
                (fb, x2, v2, fa, x1, v1, e1)
            } else {
                (fa, x1, v1, fb, x2, v2, e2)
            };
            let section = if flip {
                super::rod::box_elem(m, d, f2, e2)
            } else {
                super::rod::box_elem(m, d, f1, e1)
            };
            if let Some((bp, bm, bs)) = section {
                if ft.dim == 2 {
                    let (nbr, _, _) = super::collision_flex::tri_neighbors(ft, et, -1, -1);
                    let nbr = nbr.map(|n| n.map(|v| xt[v]));
                    Ok(reversed(
                        super::collision_flex::box_triangle(
                            mg, bp, &bm, bs, xt[vt[0]], xt[vt[1]], xt[vt[2]], ft.radius, nbr,
                        ),
                        flip,
                    ))
                } else {
                    let v = [xt[vt[0]], xt[vt[1]], xt[vt[2]], xt[vt[3]]];
                    super::collision_flex::box_tetrahedron(mg, bp, &bm, bs, &v, ft.radius)
                        .map(|c| reversed(c.into_iter().collect(), flip))
                }
            } else if ft.dim == 2 {
                let (pos, mat, size) = edge_capsule(xr, vr, fr.radius);
                // (An interpolated flex's vertices have no body.)
                let body = |v: usize| {
                    if fr.order == 0 {
                        fr.vertbody[v] as i64
                    } else {
                        -1
                    }
                };
                let (nbr, own, active) =
                    super::collision_flex::tri_neighbors(ft, et, body(vr[0]), body(vr[1]));
                let nbr = nbr.map(|n| n.map(|v| xt[v]));
                Ok(reversed(
                    super::collision_flex::capsule_triangle(
                        mg, pos, &mat, size, xt[vt[0]], xt[vt[1]], xt[vt[2]], ft.radius, nbr, own,
                        active,
                    ),
                    flip,
                ))
            } else {
                let v = [xt[vt[0]], xt[vt[1]], xt[vt[2]], xt[vt[3]]];
                super::collision_flex::capsule_tetrahedron(
                    mg, xr[vr[0]], xr[vr[1]], fr.radius, &v, ft.radius,
                )
                .map(|c| reversed(c.into_iter().collect(), flip))
            }
        }
        (2, 2) => super::collision_flex::triangle_triangle(
            mg,
            &[x1[v1[0]], x1[v1[1]], x1[v1[2]]],
            fa.radius,
            &[x2[v2[0]], x2[v2[1]], x2[v2[2]]],
            fb.radius,
        )
        .map(|c| c.into_iter().collect())
        .map_err(|_| ()),
        _ => Err(()),
    };
    let con: Vec<Pre> = if let Ok(c) = analytic {
        c
    } else {
        let pts1: Vec<V3> = v1.iter().map(|&v| x1[v]).collect();
        let pts2: Vec<V3> = v2.iter().map(|&v| x2[v]).collect();
        let centre = |b: &[f64; 6]| [b[0], b[1], b[2]];
        let c1 = centre(&d.flexelem_aabb[f1][e1]);
        let c2 = centre(&d.flexelem_aabb[f2][e2]);
        let mut o1 = gjk::Obj::flex(pts1, c1, fa.radius, mg);
        let mut o2 = gjk::Obj::flex(pts2, c2, fb.radius, mg);
        penetrate(m, &mut o1, &mut o2, 1, mg)
    };
    if con.is_empty() {
        return;
    }
    let params = contact_param_sides(m, &Side::flex(fa), &Side::flex(fb));
    for c in con {
        let ids = Ids {
            geom: [usize::MAX; 2],
            flex: [Some(f1), Some(f2)],
            elem: [Some(e1), Some(e2)],
            vert: [None, None],
        };
        push_ff_contact(m, d, c, margin, params, ids);
    }
}

/// A segment as a capsule (`mj_makeCapsule`).
fn edge_capsule(x: &[V3], v: &[usize], radius: f64) -> (V3, M3, V3) {
    let (a, b) = (x[v[0]], x[v[1]]);
    let mut dif = sub(a, b);
    let half = 0.5 * normalize(&mut dif);
    (
        scl(add(a, b), 0.5),
        quat_to_mat(quat_z2vec(dif)),
        [radius, half, 0.0],
    )
}

/// A flex vertex against one of its own elements (`mj_collideElemVert`).
fn collide_elem_vert(m: &Model, d: &mut Data, fi: usize, e: usize, v: usize) {
    let f = &m.flexes[fi];
    let margin = assign_margin(m, f.exact.margin);
    let radius = f.radius;
    let x = &d.flexvert_xpos[fi];
    let vert = x[v];
    let aabb = d.flexelem_aabb[fi][e];
    let rbound = margin + radius;
    if aabb[0] - aabb[3] > vert[0] + rbound
        || aabb[1] - aabb[4] > vert[1] + rbound
        || aabb[2] - aabb[5] > vert[2] + rbound
        || aabb[0] + aabb[3] < vert[0] - rbound
        || aabb[1] + aabb[4] < vert[1] - rbound
        || aabb[2] + aabb[5] < vert[2] - rbound
    {
        return;
    }
    let dim = f.dim;
    let ev = &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)];
    let eye: M3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let con: Vec<Pre> = match dim {
        1 => {
            let (p, mm, sz) = edge_capsule(x, ev, radius);
            sphere_capsule(0.0, vert, &eye, [radius, 0.0, 0.0], p, &mm, sz)
                .into_iter()
                .collect()
        }
        2 => sphere_triangle(0.0, vert, radius, x[ev[0]], x[ev[1]], x[ev[2]], radius)
            .into_iter()
            .collect(),
        _ => {
            let pts: Vec<V3> = ev.iter().map(|&k| x[k]).collect();
            let c = [aabb[0], aabb[1], aabb[2]];
            let mut o1 = gjk::Obj::flex(vec![vert], vert, radius, 0.0);
            let mut o2 = gjk::Obj::flex(pts, c, radius, 0.0);
            penetrate(m, &mut o1, &mut o2, 1, 0.0)
        }
    };
    if con.is_empty() {
        return;
    }
    let params = contact_param_sides(m, &Side::flex(f), &Side::flex(f));
    for c in con {
        let ids = Ids {
            geom: [usize::MAX; 2],
            flex: [Some(fi), Some(fi)],
            elem: [None, Some(e)],
            vert: [Some(v), None],
        };
        push_ff_contact(m, d, c, 0.0, params, ids);
    }
}

/// A tetrahedron's vertex against its opposite face's plane (`planeVertex`).
fn plane_vertex(x: &[V3], rad: f64, t0: usize, t1: usize, t2: usize, v: usize) -> Option<Pre> {
    let e1 = sub(x[t1], x[t0]);
    let e2 = sub(x[t2], x[t0]);
    let ev = sub(x[v], x[t0]);
    let mut nrm = cross(e1, e2);
    normalize(&mut nrm);
    let dst = dot(ev, nrm);
    if dst <= -2.0 * rad {
        return None;
    }
    Some(Pre {
        dist: -dst - 2.0 * rad,
        normal: scl(nrm, -1.0),
        tangent: [0.0; 3],
        pos: add_scl(x[v], nrm, -0.5 * dst),
    })
}

/// A flex's internal contacts (`mj_collideFlexInternal`): its element-
/// vertex pairs, and in a solid each vertex against its opposite face.
fn flex_internal(m: &Model, d: &mut Data, fi: usize) {
    let f = &m.flexes[fi];
    for &[e, v] in &f.evpair {
        collide_elem_vert(m, d, fi, e, v);
    }
    if f.dim != 3 {
        return;
    }
    let (_, friction, sol, adhesion) = contact_param_sides(m, &Side::flex(f), &Side::flex(f));
    let params = (1, friction, sol, adhesion);
    let x = d.flexvert_xpos[fi].clone();
    for e in 0..f.elem.len() / 4 {
        let ed = &f.elem[4 * e..4 * e + 4];
        for [a, b, c, v] in [
            [ed[0], ed[1], ed[2], ed[3]],
            [ed[0], ed[2], ed[3], ed[1]],
            [ed[0], ed[3], ed[1], ed[2]],
            [ed[1], ed[3], ed[2], ed[0]],
        ] {
            if let Some(pre) = plane_vertex(&x, f.radius, a, b, c, v) {
                let ids = Ids {
                    geom: [usize::MAX; 2],
                    flex: [Some(fi), Some(fi)],
                    elem: [Some(e), None],
                    vert: [None, Some(v)],
                };
                push_ff_contact(m, d, pre, 0.0, params, ids);
            }
        }
    }
}

/// A flex's elements against each other by sweep and prune along the
/// longest side of its box (`mj_collideFlexSAPPairs`), that side in single
/// precision as `mj_SAP` sorts it: a box leaves the sweep only once it ends
/// before another begins, so boxes that just touch are paired.
fn flex_sap(m: &Model, d: &mut Data, fi: usize) {
    let f = &m.flexes[fi];
    let elid: Vec<usize> = (0..f.elem.len() / (f.dim + 1))
        .filter(|&e| f.elem_active(e))
        .collect();
    let n = elid.len();
    if n < 2 {
        return;
    }
    // Particles' boxes reach out by half their pair's margin and gap.
    let fl = &m.flexes[fi];
    let pad = if fl.dim == 0 {
        ((assign_margin(m, 2.0 * fl.exact.margin) + 2.0 * fl.exact.gap) / 2.0).max(0.0)
    } else {
        0.0
    };
    let aamm: Vec<[f64; 6]> = elid
        .iter()
        .map(|&e| {
            let b = d.flexelem_aabb[fi][e];
            [
                b[0] - b[3] - pad,
                b[1] - b[4] - pad,
                b[2] - b[5] - pad,
                b[0] + b[3] + pad,
                b[1] + b[4] + pad,
                b[2] + b[5] + pad,
            ]
        })
        .collect();
    let root = d.flex_bvh[fi][0];
    let axis = if root[3] > root[4] && root[3] > root[5] {
        0
    } else if root[4] > root[5] {
        1
    } else {
        2
    };
    let (ay, az) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    // A stable sort, as MuJoCo's are.
    let mut sorted: Vec<(f32, usize)> = aamm
        .iter()
        .enumerate()
        .map(|(i, a)| (a[axis] as f32, i))
        .collect();
    sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut active: Vec<usize> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let maxpair = (n * (n - 1) / 2).min(1_000_000);
    'sweep: for &(min, id) in &sorted {
        let b = &aamm[id];
        if (b[axis + 3] as f32) < min {
            continue;
        }
        active.retain(|&i| !((aamm[i][axis + 3] as f32) < min));
        for &id1 in &active {
            let a = &aamm[id1];
            if a[ay] > b[ay + 3] || b[ay] > a[ay + 3] || a[az] > b[az + 3] || b[az] > a[az + 3] {
                continue;
            }
            pairs.push((id1, id));
            if pairs.len() >= maxpair {
                break 'sweep;
            }
        }
        active.push(id);
    }
    for (i1, i2) in pairs {
        collide_elems(m, d, fi, elid[i1], fi, elid[i2]);
    }
}

/// Two flex hierarchies together (`mj_collideTree`'s flex : flex), a flex
/// with itself visiting each pair of nodes once.
fn flex_tree(m: &Model, d: &mut Data, f1: usize, f2: usize) {
    let (b1, b2) = (&m.flexes[f1].bvh, &m.flexes[f2].bvh);
    // Without the midphase or a hierarchy, every element of one against
    // every element of the other.
    if !m.opt.midphase || b1.nodeid.is_empty() || b2.nodeid.is_empty() {
        let active = |f: usize| {
            let f = &m.flexes[f];
            (0..f.elem.len() / (f.dim + 1)).filter(|&e| f.elem_active(e))
        };
        for e1 in active(f1) {
            for e2 in active(f2) {
                collide_elems(m, d, f1, e1, f2, e2);
            }
        }
        return;
    }
    let (a1, a2) = (d.flex_bvh[f1].clone(), d.flex_bvh[f2].clone());
    // (Without margin or gap in self-collisions, but for particles.)
    let (e1, e2) = (&m.flexes[f1].exact, &m.flexes[f2].exact);
    let margin = if f1 == f2 && m.flexes[f1].dim > 0 {
        0.0
    } else {
        assign_margin(m, e1.margin + e2.margin) + e1.gap + e2.gap
    };
    let mut stack = vec![(0usize, 0usize)];
    while let Some((n1, n2)) = stack.pop() {
        let leaf1 = b1.child[n1] == [-1, -1];
        let leaf2 = b2.child[n2] == [-1, -1];
        if f1 == f2 && n1 > n2 {
            continue;
        }
        if leaf1 && leaf2 {
            collide_elems(m, d, f1, b1.nodeid[n1] as usize, f2, b2.nodeid[n2] as usize);
            continue;
        }
        if boxes_apart(&a1[n1], &a2[n2], margin) {
            continue;
        }
        let push1 = |stack: &mut Vec<(usize, usize)>| {
            for k in 0..2 {
                if b1.child[n1][k] != -1 {
                    stack.push((b1.child[n1][k] as usize, n2));
                }
            }
        };
        let push2 = |stack: &mut Vec<(usize, usize)>| {
            for k in 0..2 {
                if b2.child[n2][k] != -1 {
                    stack.push((n1, b2.child[n2][k] as usize));
                }
            }
        };
        if !leaf1 && leaf2 {
            push1(&mut stack);
        } else if leaf1 && !leaf2 {
            push2(&mut stack);
        } else {
            let (a, c) = (&a1[n1], &a2[n2]);
            let (x1, y1, z1) = (a[3] - a[0], a[4] - a[1], a[5] - a[2]);
            let (x2, y2, z2) = (c[3] - c[0], c[4] - c[1], c[5] - c[2]);
            if x1 * y1 + y1 * z1 + z1 * x1 > x2 * y2 + y2 * z2 + z2 * x2 {
                push1(&mut stack);
            } else {
                push2(&mut stack);
            }
        }
    }
}

/// Flexes against flexes, then each flex against itself (the end of
/// `mj_collision`).
fn flex_flex(m: &Model, d: &mut Data, found: &[(usize, usize)]) {
    let nf = m.flexes.len();
    let nb = m.bodies.len();
    let can = |a: &super::flex::Flex, b: &super::flex::Flex| {
        (a.contype & b.conaffinity) != 0 || (b.contype & a.conaffinity) != 0
    };
    for f1 in 0..nf {
        for f2 in f1 + 1..nf {
            // (The IPC step sees to its own.)
            if found.binary_search(&(nb + f1, nb + f2)).is_err()
                || !can(&m.flexes[f1], &m.flexes[f2])
                || super::ccd::owns_flex_flex(m, f1, f2)
            {
                continue;
            }
            if super::sleep::filtering(m, d)
                && super::sleep::flex(m, d, f1) != super::sleep::State::Awake
                && super::sleep::flex(m, d, f2) != super::sleep::State::Awake
            {
                continue;
            }
            let before = d.contacts.len();
            flex_tree(m, d, f1, f2);
            let mut added: Vec<Contact> = d.contacts.drain(before..).collect();
            added.sort_by_key(|c| c.elem);
            dedup_elem_contacts(m, d, f1, f2, &mut added);
            // One filter group when both flexes are reducible.
            if (m.flexes[f1].rigid || m.flexes[f1].order > 0)
                && (m.flexes[f2].rigid || m.flexes[f2].order > 0)
            {
                filter_flex_contacts(&mut added);
            }
            d.contacts.extend(added);
        }
    }
    for fi in 0..nf {
        let f = &m.flexes[fi];
        if f.rigid || (f.contype & f.conaffinity) == 0 || super::ccd::owns_flex_flex(m, fi, fi) {
            continue;
        }
        if super::sleep::filtering(m, d)
            && super::sleep::flex(m, d, fi) == super::sleep::State::Asleep
        {
            continue;
        }
        if f.exact.internal {
            let before = d.contacts.len();
            flex_internal(m, d, fi);
            let mut added: Vec<Contact> = d.contacts.drain(before..).collect();
            filter_flex_contacts(&mut added);
            d.contacts.extend(added);
        }
        // `selfcollide`: 0 none, 1 narrow, 2 bvh, 3 sap, 4 auto.
        let mode = f.exact.selfcollide;
        if mode == 0 {
            continue;
        }
        let before = d.contacts.len();
        // (`auto` in an interpolated volume groups the elements by cell,
        // `mj_collideFlexCellPairs`: every pair without a common node, in
        // order, as the direct loop gives them.)
        let cells = mode == 4 && f.order > 0 && !f.shell;
        if m.opt.midphase && mode == 4 && f.dim == 0 {
            particle_pairs(m, d, fi);
        } else if m.opt.midphase && mode != 1 && !cells && !f.bvh.nodeid.is_empty() {
            if mode == 2 || (mode == 4 && f.dim == 3) {
                flex_tree(m, d, fi, fi);
                // In the pairs' order (`sortTreePairs`).
                d.contacts[before..].sort_by_key(|c| c.elem);
            } else {
                flex_sap(m, d, fi);
            }
        } else {
            let ne = f.elem.len() / (f.dim + 1);
            for e1 in 0..ne {
                if !f.elem_active(e1) {
                    continue;
                }
                for e2 in e1 + 1..ne {
                    if f.elem_active(e2) {
                        collide_elems(m, d, fi, e1, fi, e2);
                    }
                }
            }
        }
        let mut added: Vec<Contact> = d.contacts.drain(before..).collect();
        dedup_elem_contacts(m, d, fi, fi, &mut added);
        if f.order > 0 {
            filter_flex_contacts(&mut added);
        }
        d.contacts.extend(added);
    }
}

/// A particle flex's self-collisions (`mj_collideFlexHashPairs`): the pairs
/// within two radii, found through a grid of cells that size, in order.
fn particle_pairs(m: &Model, d: &mut Data, fi: usize) {
    // Particles honour their margin and gap.
    let f = &m.flexes[fi];
    let margin = assign_margin(m, 2.0 * f.exact.margin) + 2.0 * f.exact.gap;
    let cutoff = 2.0 * f.radius + margin;
    if cutoff <= 0.0 {
        return;
    }
    let x = &d.flexvert_xpos[fi];
    let cell = |p: &V3| p.map(|c| (c / cutoff).floor() as i64);
    let mut grid: std::collections::HashMap<[i64; 3], Vec<usize>> =
        std::collections::HashMap::new();
    for (i, p) in x.iter().enumerate() {
        grid.entry(cell(p)).or_default().push(i);
    }
    let mut pairs = Vec::new();
    for (i, p) in x.iter().enumerate() {
        let start = pairs.len();
        let c = cell(p);
        for k in 0..27 {
            let n = [c[0] + k / 9 - 1, c[1] + k / 3 % 3 - 1, c[2] + k % 3 - 1];
            for &j in grid.get(&n).into_iter().flatten() {
                let dif = sub(x[j], *p);
                if j > i && dif[0] * dif[0] + dif[1] * dif[1] + dif[2] * dif[2] <= cutoff * cutoff {
                    pairs.push((i, j));
                }
            }
        }
        pairs[start..].sort_unstable();
    }
    for (i, j) in pairs {
        collide_elems(m, d, fi, i, fi, j);
    }
}

/// The contacts of one flex pair's elements, in the pairs' order, less
/// those adjacent elements repeat for a shared feature
/// (`dedupFlexPreContacts` over an element : element run).
fn dedup_elem_contacts(m: &Model, d: &Data, f1: usize, f2: usize, added: &mut Vec<Contact>) {
    if added
        .iter()
        .any(|c| c.elem[0].is_none() || c.elem[1].is_none())
    {
        return;
    }
    let mut items: Vec<super::collision_flex::ElemPre> = added
        .iter()
        .enumerate()
        .map(|(k, c)| super::collision_flex::ElemPre {
            e0: c.elem[0].unwrap(),
            e1: c.elem[1],
            sub_g: -1,
            tag: k,
            pre: Pre {
                dist: c.dist,
                pos: c.pos,
                normal: [c.frame[0], c.frame[1], c.frame[2]],
                tangent: [0.0; 3],
            },
        })
        .collect();
    super::collision_flex::dedup(m, d, None, f1, Some(f2), &mut items);
    let mut keep = vec![false; added.len()];
    for it in &items {
        keep[it.tag] = true;
    }
    let mut k = 0;
    added.retain(|_| {
        k += 1;
        keep[k - 1]
    });
}

/// A plane against every vertex of a flex (`mj_collidePlaneFlex`).
fn plane_flex(m: &Model, d: &mut Data, g: usize, fi: usize) {
    let f = &m.flexes[fi];
    let radius = f.radius;
    let pos = d.geom_xpos[g];
    let mat = d.geom_xmat[g];
    let nrm = [mat[2], mat[5], mat[8]];
    let margin = assign_margin(m, m.geoms[g].margin + f.exact.margin);
    let gap = m.geoms[g].gap + f.exact.gap;
    let section = super::rod::box_size(f);
    for i in 0..f.vertbody.len() {
        let v = d.flexvert_xpos[fi][i];
        let dif = sub(v, pos);
        let dist = dif[0] * nrm[0] + dif[1] * nrm[1] + dif[2] * nrm[2];
        // A box-section rod by two corners of its section at the vertex.
        if let Some([sa, sb]) = section {
            if dist > margin + gap + (sa * sa + sb * sb).sqrt() {
                continue;
            }
            if let Some((_, em, _)) =
                super::rod::vert_elem(f, i).and_then(|e| super::rod::box_elem(m, d, fi, e))
            {
                let (m1, m2) = (col(&em, 0), col(&em, 1));
                let (n1, n2) = (dot(nrm, m1), dot(nrm, m2));
                let s1 = if n1 >= 0.0 { -1.0 } else { 1.0 };
                let s2 = if n2 >= 0.0 { -1.0 } else { 1.0 };
                let mut c1 = [s1 * sa; 2];
                let mut c2 = [s2 * sb; 2];
                if sa * n1.abs() <= sb * n2.abs() {
                    c1[1] = -c1[0];
                } else {
                    c2[1] = -c2[0];
                }
                for k in 0..2 {
                    let corner = [0, 1, 2].map(|r| c1[k] * m1[r] + c2[k] * m2[r]);
                    let ldist = dot(corner, nrm);
                    if dist + ldist > margin + gap || (k == 1 && ldist > 0.0) {
                        continue;
                    }
                    let cd = dist + ldist;
                    let pre = Pre {
                        dist: cd,
                        pos: add_scl(add(v, corner), nrm, -cd / 2.0),
                        normal: nrm,
                        tangent: [0.0; 3],
                    };
                    push_flex_contact(m, d, g, fi, pre, margin, None, Some(i));
                }
                continue;
            }
        }
        if dist > margin + gap + radius {
            continue;
        }
        let cd = dist - radius;
        let s = -cd * 0.5 - radius;
        let p = [v[0] + nrm[0] * s, v[1] + nrm[1] * s, v[2] + nrm[2] * s];
        let pre = Pre {
            dist: cd,
            pos: p,
            normal: nrm,
            tangent: [0.0; 3],
        };
        push_flex_contact(m, d, g, fi, pre, margin, None, Some(i));
    }
}

/// One geom : element pair of a body : flex collision with its
/// precontacts: its filter group, and for a height field the prism and
/// what merging the prisms' contacts takes (the field's columns less one,
/// the squared tolerance).
struct ElemPair {
    grp: i64,
    g: usize,
    e: usize,
    sub: i64,
    con: Vec<Pre>,
    hf: Option<(usize, f64)>,
}

/// A height field against one flex element, prism by prism
/// (`mjc_SubGeomElem`), the rejected fallbacks resolved
/// (`resolveRejectedPreContacts`).
#[allow(clippy::type_complexity)]
fn geom_elem_hfield(
    m: &Model,
    d: &Data,
    g: usize,
    fi: usize,
    e: usize,
) -> Option<(Vec<(i32, Vec<Pre>, bool)>, usize, f64)> {
    let f = &m.flexes[fi];
    let geom = &m.geoms[g];
    let margin = assign_margin(m, geom.margin + f.exact.margin);
    let gap = geom.gap + f.exact.gap;
    let ev = &f.elem[(f.dim + 1) * e..(f.dim + 1) * (e + 1)];
    if f.order == 0 && ev.iter().any(|&v| f.vertbody[v] == geom.body) {
        return None;
    }
    let x = &d.flexvert_xpos[fi];
    let pts: Vec<V3> = ev.iter().map(|&v| x[v]).collect();
    let (mut runs, nc, tol2) = hfield_elem_runs(m, d, g, &pts, f.radius, margin + gap)?;
    hfield_resolve(&mut runs);
    Some((runs, nc, tol2))
}

/// A geom against one flex element (`mj_collideGeomElem`).
fn geom_elem(m: &Model, d: &Data, g: usize, fi: usize, e: usize) -> Vec<Pre> {
    let f = &m.flexes[fi];
    let geom = &m.geoms[g];
    let margin = assign_margin(m, geom.margin + f.exact.margin);
    let gap = geom.gap + f.exact.gap;
    let dim = f.dim;
    let ev = &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)];
    // Not against an element with a vertex on the geom's own body.
    // (An interpolated flex's vertices have no body.)
    if f.order == 0 && ev.iter().any(|&v| f.vertbody[v] == geom.body) {
        return Vec::new();
    }
    let x = &d.flexvert_xpos[fi];
    let (pos, mat, size) = (d.geom_xpos[g], d.geom_xmat[g], geom.size);
    let mg = margin + gap;
    let rt = f.radius;
    let con: Vec<Pre> = match (dim, geom.ty) {
        // A particle is a sphere (and first of the pair, so the normals of
        // all but a sphere's contact are reversed).
        (0, GeomType::Sphere | GeomType::Capsule | GeomType::Cylinder | GeomType::Box) => {
            let (v, vm, vs) = (x[ev[0]], IDENT, [rt, 0.0, 0.0]);
            let c = match geom.ty {
                GeomType::Sphere => {
                    return sphere_sphere(mg, pos, &mat, size[0], v, &vm, rt)
                        .into_iter()
                        .collect()
                }
                GeomType::Capsule => sphere_capsule(mg, v, &vm, vs, pos, &mat, size),
                GeomType::Cylinder => sphere_cylinder(mg, v, &vm, vs, pos, &mat, size),
                _ => sphere_box(mg, v, vs, pos, &mat, size),
            };
            c.into_iter()
                .map(|c| Pre {
                    normal: scl(c.normal, -1.0),
                    ..c
                })
                .collect()
        }
        (1, GeomType::Sphere | GeomType::Capsule | GeomType::Box) => {
            // A box-section rod's element is a box (`mj_rodBoxElem`).
            if let Some((bp, bm, bs)) = super::rod::box_elem(m, d, fi, e) {
                return match geom.ty {
                    GeomType::Sphere => {
                        sphere_box(mg, pos, size, bp, &bm, bs).into_iter().collect()
                    }
                    GeomType::Capsule => capsule_box(mg, pos, &mat, size, bp, &bm, bs),
                    _ => box_box(mg, pos, &mat, size, bp, &bm, bs),
                };
            }
            // The edge as a capsule (`mj_makeCapsule`).
            let (v1, v2) = (x[ev[0]], x[ev[1]]);
            let mut dif = sub(v1, v2);
            let half = 0.5 * normalize(&mut dif);
            let cs = [rt, half, 0.0];
            let cp = scl(add(v1, v2), 0.5);
            let cm = quat_to_mat(quat_z2vec(dif));
            match geom.ty {
                GeomType::Sphere => sphere_capsule(mg, pos, &mat, size, cp, &cm, cs)
                    .into_iter()
                    .collect(),
                GeomType::Capsule => capsule_capsule(mg, pos, &mat, size, cp, &cm, cs),
                _ => capsule_box(mg, cp, &cm, cs, pos, &mat, size)
                    .into_iter()
                    .map(|mut c| {
                        // The box is second: normals reversed.
                        c.normal = scl(c.normal, -1.0);
                        c
                    })
                    .collect(),
            }
        }
        (2, GeomType::Sphere) => {
            sphere_triangle(mg, pos, size[0], x[ev[0]], x[ev[1]], x[ev[2]], rt)
                .into_iter()
                .collect()
        }
        (2, GeomType::Box) => {
            let (nbr, _, _) = super::collision_flex::tri_neighbors(f, e, -1, -1);
            let nbr = nbr.map(|n| n.map(|v| x[v]));
            super::collision_flex::box_triangle(
                mg, pos, &mat, size, x[ev[0]], x[ev[1]], x[ev[2]], rt, nbr,
            )
        }
        (2, GeomType::Capsule) => {
            let (nbr, own, active) =
                super::collision_flex::tri_neighbors(f, e, geom.body as i64, -1);
            let nbr = nbr.map(|n| n.map(|v| x[v]));
            super::collision_flex::capsule_triangle(
                mg, pos, &mat, size, x[ev[0]], x[ev[1]], x[ev[2]], rt, nbr, own, active,
            )
        }
        (_, GeomType::HField) => {
            let pts: Vec<V3> = ev.iter().map(|&v| x[v]).collect();
            hfield_elem(m, d, g, &pts, rt, mg)
        }
        // Any other geom: GJK against the element (`mjc_ConvexElem`), and a
        // degenerate tetrahedron against any.
        _ => {
            let tet = if dim == 3 {
                let v = [x[ev[0]], x[ev[1]], x[ev[2]], x[ev[3]]];
                match geom.ty {
                    GeomType::Sphere | GeomType::Capsule => {
                        let len = if geom.ty == GeomType::Capsule {
                            size[1]
                        } else {
                            0.0
                        };
                        let axis = col(&mat, 2);
                        let (p1, p2) = (add_scl(pos, axis, -len), add_scl(pos, axis, len));
                        super::collision_flex::capsule_tetrahedron(mg, p1, p2, size[0], &v, rt)
                    }
                    GeomType::Box => {
                        super::collision_flex::box_tetrahedron(mg, pos, &mat, size, &v, rt)
                    }
                    _ => Err(()),
                }
            } else {
                Err(())
            };
            if let Ok(c) = tet {
                return c.into_iter().collect();
            }
            let pts: Vec<V3> = ev.iter().map(|&v| x[v]).collect();
            let mut o1 = ccd_obj(m, d, g, mg);
            let mut o2 = gjk::Obj::flex(pts.clone(), elem_center(&pts), rt, mg);
            // (A cloth's normals against cylinders and ellipsoids are
            // fixed after the deduplication.)
            penetrate(m, &mut o1, &mut o2, 1, mg)
        }
    };
    con
}

/// A height field against a flex element (`mjc_SubConvexElem` over the
/// prisms the driver expands the pair into): the element's box in the
/// field's frame picks the cells, each prism that reaches up to it
/// collides with the element, and the prisms' contacts are merged.
fn hfield_elem(m: &Model, d: &Data, g: usize, pts: &[V3], radius: f64, margin: f64) -> Vec<Pre> {
    match hfield_elem_runs(m, d, g, pts, radius, margin) {
        Some((runs, nc, tol2)) => hfield_merge(runs, nc, tol2),
        None => Vec::new(),
    }
}

/// [`hfield_elem`] before the merge: each prism's contacts (and whether
/// its contact was rejected), the field's columns less one, and the
/// squared tolerance of the merge.
#[allow(clippy::type_complexity)]
fn hfield_elem_runs(
    m: &Model,
    d: &Data,
    g: usize,
    pts: &[V3],
    radius: f64,
    margin: f64,
) -> Option<(Vec<(i32, Vec<Pre>, bool)>, usize, f64)> {
    let hf = m.geoms[g].hfield.as_ref()?;
    let (nrow, ncol) = (hf.nrow, hf.ncol);
    let size = hf.sizes();
    let (hpos, hmat) = (d.geom_xpos[g], &d.geom_xmat[g]);
    let pad = radius + margin;
    let mut aamm: [f64; 6] = [1e10, 1e10, 1e10, -1e10, -1e10, -1e10];
    let (mut lo, mut hi) = (pts[0], pts[0]);
    for p in pts {
        let e = mat_t_vec(hmat, sub(*p, hpos));
        for c in 0..3 {
            aamm[c] = aamm[c].min(e[c]);
            aamm[c + 3] = aamm[c + 3].max(e[c]);
            lo[c] = lo[c].min(p[c]);
            hi[c] = hi[c].max(p[c]);
        }
    }
    for c in 0..3 {
        aamm[c] -= pad;
        aamm[c + 3] += pad;
    }
    let zmin = aamm[2];
    let (rmin, rmax, cmin, cmax) = nonconvex::hfield_bounds_to_subgrid(size, nrow, ncol, &aamm)?;
    let center = elem_center(pts);
    let mut runs = Vec::new();
    for r in rmin..rmax {
        for c in cmin..cmax {
            let mask = nonconvex::hfield_cell_mask(&hf.elevation, ncol, size[2], r, c, zmin);
            for tri in 0..2 {
                if mask & (1 << tri) == 0 {
                    continue;
                }
                let prism = nonconvex::hfield_prism_id(r, c, tri, ncol - 1);
                let mut o1 = ccd_obj(m, d, g, margin);
                nonconvex::init_hfield_prism(&mut o1, prism);
                let mut o2 = gjk::Obj::flex(pts.to_vec(), center, radius, margin);
                let (con, rejected) = penetrate_sub(m, &mut o1, &mut o2, 1, margin);
                runs.push((prism, con, rejected));
            }
        }
    }
    // The element's largest half-extent, as its box (`flexelem_aabb`) has
    // it.
    let re = (0..3)
        .map(|c| 0.5 * (hi[c] - lo[c]) + radius)
        .fold(f64::MIN, f64::max);
    let tol2 = nonconvex::dedupe_tol2(m.geoms[g].rbound, re);
    Some((runs, ncol - 1, tol2))
}

/// The centre of an element's box (`flexelem_aabb`).
fn elem_center(pts: &[V3]) -> V3 {
    let (mut lo, mut hi) = (pts[0], pts[0]);
    for p in &pts[1..] {
        for c in 0..3 {
            lo[c] = lo[c].min(p[c]);
            hi[c] = hi[c].max(p[c]);
        }
    }
    [0, 1, 2].map(|c| 0.5 * (hi[c] + lo[c]))
}

/// A contact's normal from the smooth geoms' own surfaces at its point —
/// spheres, capsules, ellipsoids, a cylinder's round wall — averaged when
/// both sides have one (`mjc_fixNormal`).
fn fix_normal(m: &Model, d: &Data, con: &mut Pre, g1: Option<usize>, g2: Option<usize>) {
    let ty = |g: Option<usize>| {
        g.map(|g| m.geoms[g].ty).filter(|t| {
            matches!(
                t,
                GeomType::Sphere | GeomType::Capsule | GeomType::Ellipsoid | GeomType::Cylinder
            )
        })
    };
    let gid = [g1, g2];
    let types = [ty(g1), ty(g2)];
    if types.iter().all(|t| t.is_none()) {
        return;
    }
    let mut normal = [con.normal, scl(con.normal, -1.0)];
    let mut processed = [false; 2];
    for i in 0..2 {
        let (Some(t), Some(g)) = (types[i], gid[i]) else {
            continue;
        };
        let mat = &d.geom_xmat[g];
        let size = m.geoms[g].size;
        let pos1 = mat_t_vec(mat, sub(con.pos, d.geom_xpos[g]));
        let mut nrm = mat_t_vec(mat, normal[i]);
        match t {
            GeomType::Sphere => {
                nrm = pos1;
                processed[i] = true;
            }
            GeomType::Capsule => {
                nrm[2] = if pos1[2] < -size[1] {
                    pos1[2] + size[1]
                } else if pos1[2] > size[1] {
                    pos1[2] - size[1]
                } else {
                    0.0
                };
                nrm[0] = pos1[0];
                nrm[1] = pos1[1];
                processed[i] = true;
            }
            GeomType::Ellipsoid => {
                // Scaled by the largest semi-axis, so the solvers are
                // scale-invariant.
                let maxsize = size[0].max(size[1].max(size[2]));
                if maxsize >= MINVAL {
                    let inv = 1.0 / maxsize;
                    let (sz, p) = (scl(size, inv), scl(pos1, inv));
                    if sz[0] >= MINVAL && sz[1] >= MINVAL && sz[2] >= MINVAL {
                        let dst1 = p[0] * p[0] / (sz[0] * sz[0])
                            + p[1] * p[1] / (sz[1] * sz[1])
                            + p[2] * p[2] / (sz[2] * sz[2]);
                        processed[i] = if dst1 <= 1.0 {
                            ellipsoid_inside(&mut nrm, p, sz)
                        } else {
                            ellipsoid_outside(&mut nrm, p, sz)
                        };
                    }
                }
            }
            _ => {
                // Cylinder: the round wall only, well clear of the flat one.
                if pos1[2].abs() <= 0.95 * size[1] {
                    // At least four times closer to the round wall than to
                    // the flat one, and off the axis.
                    let r = (pos1[0] * pos1[0] + pos1[1] * pos1[1]).sqrt();
                    let dst1 = (size[1] - pos1[2].abs()).abs();
                    let dst2 = (size[0] - r).abs();
                    if r >= MINVAL && dst1 >= 4.0 * dst2 {
                        nrm = [pos1[0], pos1[1], 0.0];
                        processed[i] = true;
                    }
                }
            }
        }
        if processed[i] {
            normalize(&mut nrm);
            normal[i] = mat_vec(mat, nrm);
        }
    }
    if processed[0] && processed[1] {
        let mut n = sub(normal[0], normal[1]);
        normalize(&mut n);
        con.normal = n;
    } else if processed[0] {
        con.normal = normal[0];
    } else if processed[1] {
        con.normal = scl(normal[1], -1.0);
    }
}

/// The normal at an ellipsoid's surface nearest an inside point, by rays
/// along the normal (`mjc_ellipsoidInside`).
fn ellipsoid_inside(nrm: &mut V3, pos: V3, size: V3) -> bool {
    let s2inv = [
        1.0 / (size[0] * size[0]),
        1.0 / (size[1] * size[1]),
        1.0 / (size[2] * size[2]),
    ];
    let c =
        pos[0] * pos[0] * s2inv[0] + pos[1] * pos[1] * s2inv[1] + pos[2] * pos[2] * s2inv[2] - 1.0;
    if c > 0.0 {
        return false;
    }
    normalize(nrm);
    for iter in 0..30 {
        let a =
            nrm[0] * nrm[0] * s2inv[0] + nrm[1] * nrm[1] * s2inv[1] + nrm[2] * nrm[2] * s2inv[2];
        let b =
            pos[0] * nrm[0] * s2inv[0] + pos[1] * nrm[1] * s2inv[1] + pos[2] * nrm[2] * s2inv[2];
        let det = b * b - a * c;
        if det < MINVAL || a < MINVAL {
            return iter > 0;
        }
        let x = (-b + det.sqrt()) / a;
        if x < 0.0 {
            return iter > 0;
        }
        let pnt = add_scl(pos, *nrm, x);
        let mut newnrm = [pnt[0] * s2inv[0], pnt[1] * s2inv[1], pnt[2] * s2inv[2]];
        normalize(&mut newnrm);
        let dif = sub(*nrm, newnrm);
        let change = (dif[0] * dif[0] + dif[1] * dif[1] + dif[2] * dif[2]).sqrt();
        *nrm = newnrm;
        if change < 1e-6 {
            break;
        }
    }
    true
}

/// The normal at an ellipsoid's surface nearest an outside point, by
/// Newton on the Lagrange multiplier (`mjc_ellipsoidOutside`).
fn ellipsoid_outside(nrm: &mut V3, pos: V3, size: V3) -> bool {
    let s2 = [size[0] * size[0], size[1] * size[1], size[2] * size[2]];
    let min_s2 = s2[0].min(s2[1].min(s2[2]));
    let ps = [pos[0] * size[0], pos[1] * size[1], pos[2] * size[2]];
    let mut la = 0.0;
    for _ in 0..30 {
        let r = [1.0 / (s2[0] + la), 1.0 / (s2[1] + la), 1.0 / (s2[2] + la)];
        let u = [ps[0] * r[0], ps[1] * r[1], ps[2] * r[2]];
        let u2 = [u[0] * u[0], u[1] * u[1], u[2] * u[2]];
        let val = u2[0] + u2[1] + u2[2] - 1.0;
        if val < 1e-6 {
            break;
        }
        let deriv = -2.0 * (u2[0] * r[0] + u2[1] * r[1] + u2[2] * r[2]);
        if deriv > -MINVAL {
            break;
        }
        // Relative to the smallest denominator, so any scale exits alike.
        let delta = -val / deriv;
        if delta < 1e-6 * (min_s2 + la) {
            break;
        }
        la += delta;
    }
    *nrm = [
        pos[0] / (s2[0] + la),
        pos[1] / (s2[1] + la),
        pos[2] / (s2[2] + la),
    ];
    normalize(nrm);
    true
}

const IDENT: M3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// `mjMAXVAL`.
const MAXVAL: f64 = 1e10;

/// `mjMAXCONPAIR`.
const MAXCONPAIR: usize = 50;

/// `mjc_triWeights`: the barycentric weights of the point of triangle
/// `abc` closest to `p`, by its Voronoi regions; a collapsed or needle
/// triangle projects onto its longest edge.
pub fn tri_weights(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let bp = [p[0] - b[0], p[1] - b[1], p[2] - b[2]];
    let cp = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
    let dot1 = dot(ab, ap);
    let dot2 = dot(ac, ap);
    let dot3 = dot(ab, bp);
    let dot4 = dot(ac, bp);
    let dot5 = dot(ab, cp);
    let dot6 = dot(ac, cp);
    if dot1 <= 0.0 && dot2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    if dot3 >= 0.0 && dot4 <= dot3 {
        return [0.0, 1.0, 0.0];
    }
    if dot6 >= 0.0 && dot5 <= dot6 {
        return [0.0, 0.0, 1.0];
    }
    let va = dot3 * dot6 - dot5 * dot4;
    let vb = dot5 * dot2 - dot1 * dot6;
    let vc = dot1 * dot4 - dot3 * dot2;
    if vc <= 0.0 && dot1 >= 0.0 && dot3 <= 0.0 && dot1 > dot3 {
        let t = dot1 / (dot1 - dot3);
        return [1.0 - t, t, 0.0];
    }
    if vb <= 0.0 && dot2 >= 0.0 && dot6 <= 0.0 && dot2 > dot6 {
        let t = dot2 / (dot2 - dot6);
        return [1.0 - t, 0.0, t];
    }
    let (d43, d56) = (dot4 - dot3, dot5 - dot6);
    if va <= 0.0 && d43 >= 0.0 && d56 >= 0.0 && d43 + d56 > 0.0 {
        let t = d43 / (d43 + d56);
        return [0.0, 1.0 - t, t];
    }
    let denom = va + vb + vc;
    let pareps = 1e-11;
    let nrm = cross(ab, ac);
    let bc = [c[0] - b[0], c[1] - b[1], c[2] - b[2]];
    let (ab2, ac2, bc2) = (dot(ab, ab), dot(ac, ac), dot(bc, bc));
    let mut lmax2 = if ab2 > ac2 { ab2 } else { ac2 };
    lmax2 = if lmax2 > bc2 { lmax2 } else { bc2 };
    let clip = |x: f64| x.min(1.0).max(0.0);
    if denom <= 0.0 || dot(nrm, nrm) <= pareps * lmax2 * lmax2 {
        let mut w = [0.0; 3];
        if ab2 >= ac2 && ab2 >= bc2 {
            let s = if ab2 > 0.0 { clip(dot1 / ab2) } else { 0.0 };
            w[0] = 1.0 - s;
            w[1] = s;
        } else if ac2 >= bc2 {
            let s = clip(dot2 / ac2);
            w[0] = 1.0 - s;
            w[2] = s;
        } else {
            let s = clip(d43 / bc2);
            w[1] = 1.0 - s;
            w[2] = s;
        }
        return w;
    }
    let d = 1.0 / denom;
    let (t, u) = (vb * d, vc * d);
    [1.0 - t - u, t, u]
}

/// `simplexWeights`: the barycentric weights of the point closest to `p`
/// on the simplex of vertices `x` (one to four of them).
pub fn simplex_weights(p: V3, x: &[V3]) -> Vec<f64> {
    let n = x.len();
    let mut w = vec![0.0; n];
    if n == 1 {
        w[0] = 1.0;
    } else if n == 2 {
        let ab = sub(x[1], x[0]);
        let ap = sub(p, x[0]);
        let len2 = dot(ab, ab);
        let t = if len2 > 1e-15 {
            (dot(ap, ab) / len2).min(1.0).max(0.0)
        } else {
            0.0
        };
        w[0] = 1.0 - t;
        w[1] = t;
    } else if n == 3 {
        w.copy_from_slice(&tri_weights(p, x[0], x[1], x[2]));
    } else {
        // Inside the tetrahedron by Cramer's rule; outside, the closest
        // point over the faces, face i opposite vertex i.
        let e1 = sub(x[1], x[0]);
        let e2 = sub(x[2], x[0]);
        let e3 = sub(x[3], x[0]);
        let ep = sub(p, x[0]);
        let c = cross(e2, e3);
        let det = dot(e1, c);
        let mut inside = false;
        if det.abs() > 1e-15 {
            w[1] = dot(ep, c) / det;
            let c = cross(ep, e3);
            w[2] = dot(e1, c) / det;
            let c = cross(e2, ep);
            w[3] = dot(e1, c) / det;
            w[0] = 1.0 - w[1] - w[2] - w[3];
            inside = w[0] >= 0.0 && w[1] >= 0.0 && w[2] >= 0.0 && w[3] >= 0.0;
        }
        if inside {
            return w;
        }
        const FACE: [[usize; 3]; 4] = [[1, 2, 3], [0, 2, 3], [0, 1, 3], [0, 1, 2]];
        let mut mindist = 1e10;
        w = vec![0.25; 4];
        for (i, f) in FACE.iter().enumerate() {
            let wf = tri_weights(p, x[f[0]], x[f[1]], x[f[2]]);
            let mut cp = [0.0; 3];
            for k in 0..3 {
                for j in 0..3 {
                    cp[j] += x[f[k]][j] * wf[k];
                }
            }
            let dif = [cp[0] - p[0], cp[1] - p[1], cp[2] - p[2]];
            let dist = (dif[0] * dif[0] + dif[1] * dif[1] + dif[2] * dif[2]).sqrt();
            if dist < mindist {
                mindist = dist;
                w[i] = 0.0;
                for k in 0..3 {
                    w[f[k]] = wf[k];
                }
            }
        }
    }
    // A degenerate simplex: uniform weights.
    if w.iter().any(|x| x.is_nan() || x.abs() > 1e10) {
        return vec![1.0 / n as f64; n];
    }
    w
}

/// A sphere against a triangle of radius `rt` (`sphereTriangle`): the
/// triangle's closest point by its barycentric weights.
fn sphere_triangle(margin: f64, s: V3, rs: f64, t1: V3, t2: V3, t3: V3, rt: f64) -> Option<Pre> {
    let rbound = margin + rs + rt;
    let w = tri_weights(s, t1, t2, t3);
    let mut x = [0.0; 3];
    for k in 0..3 {
        x[k] = w[0] * t1[k] + w[1] * t2[k] + w[2] * t3[k];
    }
    let mut nrm = sub(x, s);
    let dst = normalize(&mut nrm);
    if dst > rbound {
        return None;
    }
    let dist = dst - rs - rt;
    Some(Pre {
        dist,
        pos: add_scl(s, nrm, rs + dist / 2.0),
        normal: nrm,
        tangent: [0.0; 3],
    })
}

/// MuJoCo's body-pair filter: not welded together, something moves, not a
/// parent and child (unless `filterparent` is off), not excluded.
fn body_pair_ok(m: &Model, b1: usize, b2: usize) -> bool {
    let (w1, w2) = (m.bodies[b1].weldid, m.bodies[b2].weldid);
    if w1 == w2 {
        return false;
    }
    let (n1, n2) = (m.bodies[w1].dofnum, m.bodies[w2].dofnum);
    if n1 == 0 && n2 == 0 {
        return false;
    }
    let p1 = m.bodies[m.bodies[w1].parent].weldid;
    let p2 = m.bodies[m.bodies[w2].parent].weldid;
    if m.opt.filterparent && w1 != 0 && w2 != 0 && (w1 == p2 || w2 == p1) {
        return false;
    }
    let key = (b1.min(b2), b1.max(b2));
    !m.excludes.contains(&key)
}

/// Bounding-sphere test (`mj_filterSphere`): `true` when they may touch.
pub(super) fn sphere_filter(
    m: &Model,
    d: &Data,
    sweeps: &[Sweep],
    g1: usize,
    g2: usize,
    margin: f64,
) -> bool {
    if let Some(near) = super::speculative::sphere_filter(m, d, sweeps, g1, g2, margin) {
        return near;
    }
    let (r1, r2) = (m.geoms[g1].rbound, m.geoms[g2].rbound);
    if r1 > 0.0 && r2 > 0.0 {
        let dif = sub(d.geom_xpos[g1], d.geom_xpos[g2]);
        let b = r1 + r2 + margin;
        return dot(dif, dif) <= b * b;
    }
    let plane_dist =
        |p: usize, o: usize| dot(sub(d.geom_xpos[o], d.geom_xpos[p]), col(&d.geom_xmat[p], 2));
    if m.geoms[g1].ty == GeomType::Plane && r2 > 0.0 && plane_dist(g1, g2) > margin + r2 {
        return false;
    }
    if m.geoms[g2].ty == GeomType::Plane && r1 > 0.0 && plane_dist(g2, g1) > margin + r1 {
        return false;
    }
    true
}

fn narrow(
    m: &Model,
    d: &mut Data,
    sweeps: &[Sweep],
    mut g1: usize,
    mut g2: usize,
    ipair: Option<usize>,
) {
    if m.geoms[g1].ty > m.geoms[g2].ty {
        std::mem::swap(&mut g1, &mut g2);
    }
    let (a, b) = (&m.geoms[g1], &m.geoms[g2]);
    let (margin, gap) = match ipair {
        Some(ip) => (
            if m.opt.override_contacts {
                m.opt.o_margin
            } else {
                m.pairs[ip].margin
            },
            m.pairs[ip].gap,
        ),
        None => (
            if m.opt.override_contacts {
                m.opt.o_margin
            } else {
                a.margin + b.margin
            },
            a.gap + b.gap,
        ),
    };
    let mut found = collide_pair(m, d, g1, g2, margin + gap);
    let ahead = super::speculative::contacts(m, d, sweeps, g1, g2, margin, &found);
    let speculative = !ahead.is_empty();
    if speculative {
        found = ahead;
    }
    if found.is_empty() {
        return;
    }
    let (condim, friction, sol, adhesion) = match ipair {
        Some(ip) => {
            let p = &m.pairs[ip];
            (p.condim, p.friction, p.sol, p.adhesion)
        }
        None => contact_param_sides(m, &Side::geom(a), &Side::geom(b)),
    };
    // A pair's own frictional `solref`, when it sets one (under the
    // override both are `o_solref`, as a zero here makes them).
    let solreffriction = match ipair {
        Some(ip) if !m.opt.override_contacts => m.pairs[ip].solreffriction,
        _ => [0.0; 2],
    };
    for pre in found {
        let mut frame = [0.0; 9];
        frame[..3].copy_from_slice(&pre.normal);
        frame[3..6].copy_from_slice(&pre.tangent);
        make_frame(&mut frame);
        let (solref, solimp, friction) = if m.opt.override_contacts {
            (m.opt.o_sol.solref, m.opt.o_sol.solimp, m.opt.o_friction)
        } else {
            (sol.solref, sol.solimp, friction)
        };
        let surfacevel = contact_surfacevel(m, d, [g1, g2], pre.pos, &frame);
        d.contacts.push(Contact {
            dist: pre.dist,
            pos: pre.pos,
            frame,
            includemargin: margin,
            friction: friction.map(|f| f.max(1e-5)),
            solref,
            solreffriction,
            solimp,
            mu: 0.0,
            // Adhesive contacts stay in across the gap, normal-only there.
            dim: if adhesion != 0.0 && !speculative && pre.dist >= margin {
                1
            } else {
                condim
            },
            geom: [g1, g2],
            surfacevel,
            exclude: (pre.dist >= margin && adhesion == 0.0 && !speculative) as u8,
            efc_address: None,
            adhesion,
            flex: [None; 2],
            elem: [None; 2],
            vert: [None; 2],
        });
    }
}

/// MuJoCo's collision table.
fn collide_pair(m: &Model, d: &Data, g1: usize, g2: usize, margin: f64) -> Vec<Pre> {
    use GeomType::*;
    let (p1, m1, s1) = (d.geom_xpos[g1], &d.geom_xmat[g1], m.geoms[g1].size);
    let (p2, m2, s2) = (d.geom_xpos[g2], &d.geom_xmat[g2], m.geoms[g2].size);
    match (m.geoms[g1].ty, m.geoms[g2].ty) {
        (Plane, Plane) | (Plane, HField) | (HField, HField) | (HField, Sdf) => Vec::new(),
        (HField, _) => convex_hfield(m, d, margin, g1, g2),
        (Sphere | Capsule | Ellipsoid | Cylinder | Box | Mesh | Sdf, Sdf) => {
            from_sdf(super::sdf::collide_sdf_pair(m, d, g1, g2, margin))
        }
        (Plane, Sphere) => plane_sphere(margin, p1, m1, p2, s2).into_iter().collect(),
        (Plane, Capsule) => plane_capsule(margin, p1, m1, p2, m2, s2),
        (Plane, Cylinder) => plane_cylinder(margin, p1, m1, p2, m2, s2),
        (Plane, Box) => plane_box(margin, p1, m1, p2, m2, s2),
        (Plane, Ellipsoid) | (Plane, Mesh) | (Plane, Sdf) => plane_convex(m, d, margin, g1, g2),
        (Sphere, Sphere) => sphere_sphere(margin, p1, m1, s1[0], p2, m2, s2[0])
            .into_iter()
            .collect(),
        (Sphere, Capsule) => sphere_capsule(margin, p1, m1, s1, p2, m2, s2)
            .into_iter()
            .collect(),
        (Sphere, Cylinder) => sphere_cylinder(margin, p1, m1, s1, p2, m2, s2)
            .into_iter()
            .collect(),
        (Sphere, Box) => sphere_box(margin, p1, s1, p2, m2, s2).into_iter().collect(),
        (Capsule, Capsule) => capsule_capsule(margin, p1, m1, s1, p2, m2, s2),
        (Capsule, Box) => capsule_box(margin, p1, m1, s1, p2, m2, s2),
        (Box, Box) => box_box(margin, p1, m1, s1, p2, m2, s2),
        _ => convex(m, d, margin, g1, g2),
    }
}

fn from_sdf(c: Vec<super::sdf::SdfContact>) -> Vec<Pre> {
    c.into_iter()
        .map(|c| Pre {
            dist: c.dist,
            pos: c.pos,
            normal: c.normal,
            tangent: [0.0; 3],
        })
        .collect()
}

fn plane_sphere(margin: f64, p1: V3, m1: &M3, p2: V3, s2: V3) -> Option<Pre> {
    let normal = col(m1, 2);
    let cdist = dot(sub(p2, p1), normal);
    if cdist > margin + s2[0] {
        return None;
    }
    let dist = cdist - s2[0];
    Some(Pre {
        dist,
        pos: add_scl(p2, normal, -dist / 2.0 - s2[0]),
        normal,
        tangent: [0.0; 3],
    })
}

fn plane_capsule(margin: f64, p1: V3, m1: &M3, p2: V3, m2: &M3, s2: V3) -> Vec<Pre> {
    let axis = col(m2, 2);
    let seg = scl(axis, s2[1]);
    let mut out = Vec::new();
    for end in [add(p2, seg), sub(p2, seg)] {
        if let Some(mut c) = plane_sphere(margin, p1, m1, end, s2) {
            c.tangent = axis;
            out.push(c);
        }
    }
    out
}

fn plane_cylinder(margin: f64, p1: V3, m1: &M3, p2: V3, m2: &M3, s2: V3) -> Vec<Pre> {
    let normal = col(m1, 2);
    let mut axis = col(m2, 2);
    let mut prjaxis = dot(normal, axis);
    if prjaxis > 0.0 {
        axis = scl(axis, -1.0);
        prjaxis = -prjaxis;
    }
    let dist0 = dot(sub(p2, p1), normal);
    // The component of -normal across the axis, by a double cross product.
    let mut vec = cross(axis, cross(axis, normal));
    let len_sqr = dot(vec, vec);
    if len_sqr >= MINVAL * MINVAL {
        vec = scl(vec, s2[0] / len_sqr.sqrt());
    } else {
        vec = scl(col(m2, 0), s2[0]);
    }
    let prjvec = dot(vec, normal);
    let axis = scl(axis, s2[1]);
    let prjaxis = prjaxis * s2[1];
    let mut out = Vec::new();
    let mk = |dist: f64, pos: V3| Pre {
        dist,
        pos: add_scl(pos, normal, -dist * 0.5),
        normal,
        tangent: [0.0; 3],
    };
    if dist0 + prjaxis + prjvec <= margin {
        out.push(mk(dist0 + prjaxis + prjvec, add(add(p2, vec), axis)));
    } else {
        return out;
    }
    if dist0 - prjaxis + prjvec <= margin {
        out.push(mk(dist0 - prjaxis + prjvec, sub(add(p2, vec), axis)));
    }
    let prjvec1 = -prjvec * 0.5;
    if dist0 + prjaxis + prjvec1 <= margin {
        let mut vec1 = cross(vec, axis);
        normalize(&mut vec1);
        vec1 = scl(vec1, s2[0] * 3f64.sqrt() / 2.0);
        let dist = dist0 + prjaxis + prjvec1;
        out.push(mk(dist, add_scl(add(add(p2, vec1), axis), vec, -0.5)));
        out.push(mk(dist, add_scl(add(sub(p2, vec1), axis), vec, -0.5)));
    }
    out
}

fn plane_box(margin: f64, p1: V3, m1: &M3, p2: V3, m2: &M3, s2: V3) -> Vec<Pre> {
    let norm = col(m1, 2);
    let dist = dot(sub(p2, p1), norm);
    let mut out = Vec::new();
    for i in 0..8 {
        let v = [
            if i & 1 != 0 { s2[0] } else { -s2[0] },
            if i & 2 != 0 { s2[1] } else { -s2[1] },
            if i & 4 != 0 { s2[2] } else { -s2[2] },
        ];
        let corner = mat_vec(m2, v);
        let ldist = dot(norm, corner);
        if dist + ldist > margin || ldist > 0.0 {
            continue;
        }
        let cd = dist + ldist;
        out.push(Pre {
            dist: cd,
            pos: add_scl(add(corner, p2), norm, -cd / 2.0),
            normal: norm,
            tangent: [0.0; 3],
        });
        if out.len() >= 4 {
            break;
        }
    }
    out
}

/// `sphereSphereDir`: two spheres from their separation `dir = pos2 - pos1`;
/// the contact is in the frame `p1` is given in.
fn sphere_sphere_dir(
    margin: f64,
    dir: V3,
    p1: V3,
    m1: &M3,
    r1: f64,
    m2: &M3,
    r2: f64,
) -> Option<Pre> {
    let cdist_sqr = dot(dir, dir);
    let min_dist = margin + r1 + r2;
    if cdist_sqr > min_dist * min_dist {
        return None;
    }
    let dist = cdist_sqr.sqrt() - r1 - r2;
    let mut normal = dir;
    let len = normalize(&mut normal);
    // Coincident centres: the cross product of the z axes ([1, 0, 0] when
    // those are parallel).
    if len < MINVAL {
        normal = cross(col(m1, 2), col(m2, 2));
        normalize(&mut normal);
    }
    Some(Pre {
        dist,
        pos: add_scl(p1, normal, r1 + dist / 2.0),
        normal,
        tangent: [0.0; 3],
    })
}

fn sphere_sphere(margin: f64, p1: V3, m1: &M3, r1: f64, p2: V3, m2: &M3, r2: f64) -> Option<Pre> {
    sphere_sphere_dir(margin, sub(p2, p1), p1, m1, r1, m2, r2)
}

fn sphere_capsule(margin: f64, p1: V3, m1: &M3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Option<Pre> {
    let axis = col(m2, 2);
    // The sphere's projection on the capsule's segment, from its centre.
    let vec = sub(p1, p2);
    let x = mj_clip(dot(axis, vec), -s2[1], s2[1]);
    let dir = sub(scl(axis, x), vec);
    sphere_sphere_dir(margin, dir, p1, m1, s1[0], m2, s2[0])
}

fn sphere_cylinder(margin: f64, p1: V3, m1: &M3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Option<Pre> {
    let (radius, height) = (s2[0], s2[1]);
    let axis = col(m2, 2);
    let vec = sub(p1, p2);
    let x = dot(axis, vec);
    let a_proj = scl(axis, x);
    let p_proj = sub(vec, a_proj);
    let p_proj_sqr = dot(p_proj, p_proj);
    let mut side = x.abs() < height;
    let mut cap = p_proj_sqr < radius * radius;
    if side && cap {
        if height - x.abs() < radius - p_proj_sqr.sqrt() {
            side = false;
        } else {
            cap = false;
        }
    }
    if side {
        return sphere_sphere(margin, p1, m1, s1[0], add(a_proj, p2), m2, s2[0]);
    }
    if cap {
        let flip: M3 = [
            -m2[0], m2[1], -m2[2], -m2[3], m2[4], -m2[5], -m2[6], m2[7], -m2[8],
        ];
        let (pos_cap, mat_cap) = if x > 0.0 {
            (add_scl(p2, axis, height), *m2)
        } else {
            (add_scl(p2, axis, -height), flip)
        };
        return plane_sphere(margin, pos_cap, &mat_cap, p1, s1).map(|mut c| {
            c.normal = scl(c.normal, -1.0);
            c
        });
    }
    let pp = scl(p_proj, radius / p_proj_sqr.sqrt());
    let corner = add(
        add(scl(axis, if x > 0.0 { height } else { -height }), pp),
        p2,
    );
    sphere_sphere(margin, p1, m1, s1[0], corner, m2, 0.0)
}

/// `mju_clip`.
fn mj_clip(x: f64, min: f64, max: f64) -> f64 {
    if x < min {
        min
    } else if x > max {
        max
    } else {
        x
    }
}

/// `clampSeg`: `t` clamped to `[lo, 1]`, and `s` on the first segment
/// recomputed there (`s_lo` at `t = lo`, `s_hi` at `t = 1`).
fn clamp_seg(s: f64, t: f64, s_lo: f64, s_hi: f64, lo: f64) -> [f64; 2] {
    if t < lo {
        [mj_clip(s_lo, lo, 1.0), lo]
    } else if t > 1.0 {
        [mj_clip(s_hi, lo, 1.0), 1.0]
    } else {
        [s, t]
    }
}

/// `segWeightsCore`: the weights of the closest points of two segments
/// with directions `d1`, `d2` and offset `ca`, in `[0, 1]` or, `centered`,
/// in `[-1, 1]`; two pairs when the segments are parallel.
pub(crate) fn seg_weights_core(d1: V3, d2: V3, ca: V3, centered: bool) -> Vec<[f64; 2]> {
    // sin²(0.006°), below which segments count as parallel.
    const SIN2: f64 = 1e-8;
    let lo = if centered { -1.0 } else { 0.0 };
    let dot1 = dot(d1, d1);
    let dot2 = dot(d2, d2);
    let dot3 = dot(d2, ca);
    let dot4 = dot(d1, ca);
    let dot5 = dot(d1, d2);
    if dot1 <= MINVAL && dot2 <= MINVAL {
        return vec![[0.0, 0.0]];
    }
    if dot1 <= MINVAL {
        return vec![[0.0, mj_clip(dot3 / dot2, lo, 1.0)]];
    }
    if dot2 <= MINVAL {
        return vec![[mj_clip(-dot4 / dot1, lo, 1.0), 0.0]];
    }
    // The projections of t = lo and t = 1 on d1.
    let s_lo = (if centered { -dot4 - dot5 } else { -dot4 }) / dot1;
    let s_hi = (dot5 - dot4) / dot1;
    // The determinant by Lagrange's identity, which does not cancel for
    // parallel segments.
    let cr = cross(d1, d2);
    let det = dot(cr, cr);
    if det > SIN2 * dot1 * dot2 {
        // s by the Binet-Cauchy identity.
        let cross_ca = cross(d2, ca);
        let s = mj_clip(dot(cr, cross_ca) / det, lo, 1.0);
        return vec![clamp_seg(s, (dot5 * s + dot3) / dot2, s_lo, s_hi, lo)];
    }
    // Near parallel: the closest points at both ends.
    vec![
        clamp_seg(
            lo,
            (if centered { dot3 - dot5 } else { dot3 }) / dot2,
            s_lo,
            s_hi,
            lo,
        ),
        clamp_seg(1.0, (dot5 + dot3) / dot2, s_lo, s_hi, lo),
    ]
}

/// `mjc_segWeightsCentered`: weights in `[-1, 1]` of the closest points
/// `u·a1` and `rel + v·a2` of two centred segments.
fn seg_weights_centered(a1: V3, a2: V3, rel: V3) -> Vec<[f64; 2]> {
    seg_weights_core(a1, a2, [-rel[0], -rel[1], -rel[2]], true)
}

fn capsule_capsule(margin: f64, p1: V3, m1: &M3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Vec<Pre> {
    // The scaled axes and the centres' offset: the contacts are worked out
    // relative to the first capsule's centre.
    let a1 = scl(col(m1, 2), s1[1]);
    let a2 = scl(col(m2, 2), s2[1]);
    let rel = sub(p2, p1);
    let mut out = Vec::new();
    for w in seg_weights_centered(a1, a2, rel) {
        let vec1 = scl(a1, w[0]);
        let dir = add_scl(sub(rel, vec1), a2, w[1]);
        if let Some(mut c) = sphere_sphere_dir(margin, dir, vec1, m1, s1[0], m2, s2[0]) {
            c.pos = add(c.pos, p1);
            out.push(c);
        }
    }
    out
}

fn sphere_box(margin: f64, p1: V3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Option<Pre> {
    let center = mat_t_vec(m2, sub(p1, p2));
    let mut clamped = center;
    for i in 0..3 {
        if s2[i] > 0.0 {
            clamped[i] = clamped[i].clamp(-s2[i], s2[i]);
        }
    }
    let mut tmp = sub(clamped, center);
    let mut dist = norm(tmp);
    if dist >= MINVAL {
        tmp = scl(tmp, 1.0 / dist);
    } else {
        tmp = [1.0, 0.0, 0.0];
    }
    if dist - s1[0] > margin {
        return None;
    }
    let pos;
    let normal;
    if dist <= MINVAL {
        let mut closest = (s2[0] + s2[1] + s2[2]) * 2.0;
        let mut k = 0;
        for i in 0..6 {
            let v = ((if i % 2 == 1 { 1.0 } else { -1.0 }) * s2[i / 2] - center[i / 2]).abs();
            if closest > v {
                closest = v;
                k = i;
            }
        }
        let mut nearest = [0.0; 3];
        nearest[k / 2] = if k % 2 == 1 { -1.0 } else { 1.0 };
        pos = add_scl(center, nearest, (s1[0] - closest) / 2.0);
        normal = mat_vec(m2, nearest);
        dist = -closest;
    } else {
        let deepest = add_scl(center, tmp, s1[0]);
        pos = add(scl(clamped, 0.5), scl(deepest, 0.5));
        normal = mat_vec(m2, tmp);
    }
    Some(Pre {
        dist: dist - s1[0],
        pos: add(mat_vec(m2, pos), p2),
        normal,
        tangent: [0.0; 3],
    })
}

/// `mjBOX_FASTEPS`: rounding slack of the unnormalized fast rejections.
const BOX_FASTEPS: f64 = 1e-10;

/// `segmentBoxDepth`: how deep the segment `p + t·u`, `|t| ≤ l`, is inside
/// the box `[-h, h]`, and the exit direction: the normal of the nearest
/// face of the zonotope box - segment.
fn segment_box_depth(p: V3, u: V3, l: f64, h: V3) -> (f64, V3) {
    let mut depth = MAXVAL;
    let mut n = [0.0; 3];
    for k in 0..6 {
        let mut e = [0.0; 3];
        let mut c = [0.0; 3];
        e[k % 3] = 1.0;
        c[k % 3] = 1.0;
        if k >= 3 {
            c = cross(e, u);
            if normalize(&mut c) < MINVAL {
                continue;
            }
        }
        let cp = dot(c, p);
        let d =
            (h[0] * c[0]).abs() + (h[1] * c[1]).abs() + (h[2] * c[2]).abs() + l * dot(c, u).abs()
                - cp.abs();
        if d < depth {
            depth = d;
            n = scl(c, if cp < 0.0 { -1.0 } else { 1.0 });
        }
    }
    (depth, n)
}

#[allow(clippy::too_many_lines)]
fn capsule_box(margin: f64, p1: V3, m1: &M3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Vec<Pre> {
    let halflength = s1[1];
    let mut secondpos = -4.0;
    let pos = mat_t_vec(m2, sub(p1, p2));
    let axis = mat_t_vec(m2, col(m1, 2));
    let halfaxis = scl(axis, halflength);

    // A fast separating-axis check, and whether the centreline is inside
    // the box, along the six face normals of the zonotope box - segment.
    let scale = 1.0
        + p1[0].abs()
        + p1[1].abs()
        + p1[2].abs()
        + p2[0].abs()
        + p2[1].abs()
        + p2[2].abs()
        + s1[0]
        + halflength
        + s2[0]
        + s2[1]
        + s2[2]
        + margin.abs();
    let thresh = margin + s1[0] + BOX_FASTEPS * scale;
    let thresh2 = if thresh > 0.0 { thresh * thresh } else { 0.0 };
    let d0 = s2[0].abs() + halflength * axis[0].abs() - pos[0].abs();
    let d1 = s2[1].abs() + halflength * axis[1].abs() - pos[1].abs();
    let d2 = s2[2].abs() + halflength * axis[2].abs() - pos[2].abs();
    if d0 < -thresh || d1 < -thresh || d2 < -thresh {
        return Vec::new();
    }
    // The three edge-cross normals, unnormalized.
    let mut inside = d0 > 0.0 && d1 > 0.0 && d2 > 0.0;
    for k in 0..3 {
        let (k1, k2) = ((k + 1) % 3, (k + 2) % 3);
        let cr1 = -axis[k2];
        let cr2 = axis[k1];
        let norm2 = cr1 * cr1 + cr2 * cr2;
        if norm2 < MINVAL * MINVAL {
            continue;
        }
        let cp = cr1 * pos[k1] + cr2 * pos[k2];
        let h_sum = (s2[k1] * cr1).abs() + (s2[k2] * cr2).abs();
        let du = h_sum - cp.abs();
        if du < 0.0 && (thresh <= 0.0 || du * du > thresh2 * norm2) {
            return Vec::new();
        }
        if du < -BOX_FASTEPS * (h_sum + cp.abs()) {
            inside = false;
        }
    }
    // The centreline inside the box: shifted out until it touches,
    // collided, and the contacts shifted back.
    if inside {
        let (shift, out) = segment_box_depth(pos, axis, halflength, s2);
        if shift > 0.0 {
            let shift = shift + s1[0];
            let dif = mat_vec(m2, out);
            let moved = add_scl(p1, dif, shift);
            let mut cons = capsule_box(margin + shift, moved, m1, s1, p2, m2, s2);
            for c in cons.iter_mut() {
                c.dist -= shift;
                c.pos = add_scl(c.pos, dif, -shift / 2.0);
            }
            return cons;
        }
    }

    let mut axisdir = 0;
    if halfaxis[0] > 0.0 {
        axisdir += 1;
    }
    if halfaxis[1] > 0.0 {
        axisdir += 2;
    }
    if halfaxis[2] > 0.0 {
        axisdir += 4;
    }
    // Compared against squared distances.
    let mut bestdistmax = margin + 2.0 * (s1[0] + halflength + s2[0] + s2[1] + s2[2]);
    bestdistmax *= bestdistmax;
    let mut bestdist = bestdistmax;
    let mut bestsegmentpos = 0.0;
    let mut cltype: i32 = -4;
    let mut clface: i32 = -1;
    let mut clcorner: i32 = 0;
    let mut cledge: i32 = 0;
    let mut bestboxpos = 0.0;
    for i in [-1i32, 1] {
        let mut tmp1 = add_scl(pos, halfaxis, i as f64);
        let tmp2 = tmp1;
        let (mut c1, mut c2) = (0, -1i32);
        for j in 0..3 {
            if tmp1[j] < -s2[j] {
                c1 += 1;
                c2 = j as i32;
                tmp1[j] = -s2[j];
            } else if tmp1[j] > s2[j] {
                c1 += 1;
                c2 = j as i32;
                tmp1[j] = s2[j];
            }
        }
        if c1 > 1 {
            continue;
        }
        let t = sub(tmp1, tmp2);
        let dist = dot(t, t);
        if dist < bestdist {
            bestdist = dist;
            bestsegmentpos = i as f64;
            cltype = -2 + i;
            clface = c2;
        }
    }
    for j in 0..3 {
        for i in 0..8i32 {
            if (i & (1 << j)) != 0 {
                continue;
            }
            let mut tmp3 = [
                if i & 1 != 0 { 1.0 } else { -1.0 } * s2[0],
                if i & 2 != 0 { 1.0 } else { -1.0 } * s2[1],
                if i & 4 != 0 { 1.0 } else { -1.0 } * s2[2],
            ];
            tmp3[j] = 0.0;
            let mut dif = sub(tmp3, pos);
            let ma = s2[j] * s2[j];
            let mb = -s2[j] * halfaxis[j];
            let mc = s1[1] * s1[1];
            let u = -s2[j] * dif[j];
            let v = dot(halfaxis, dif);
            let det = ma * mc - mb * mb;
            if det.abs() < MINVAL {
                continue;
            }
            let idet = 1.0 / det;
            let mut x1 = (mc * u - mb * v) * idet;
            let mut x2 = (ma * v - mb * u) * idet;
            let (mut s1c, mut s2c) = (1, 1);
            if x1 > 1.0 {
                x1 = 1.0;
                s1c = 2;
                x2 = (v - mb) * (1.0 / mc);
            } else if x1 < -1.0 {
                x1 = -1.0;
                s1c = 0;
                x2 = (v + mb) * (1.0 / mc);
            }
            if x2 > 1.0 {
                x2 = 1.0;
                s2c = 2;
                x1 = (u - mb) * (1.0 / ma);
                if x1 > 1.0 {
                    x1 = 1.0;
                    s1c = 2;
                } else if x1 < -1.0 {
                    x1 = -1.0;
                    s1c = 0;
                }
            } else if x2 < -1.0 {
                x2 = -1.0;
                s2c = 0;
                x1 = (u + mb) * (1.0 / ma);
                if x1 > 1.0 {
                    x1 = 1.0;
                    s1c = 2;
                } else if x1 < -1.0 {
                    x1 = -1.0;
                    s1c = 0;
                }
            }
            dif = sub(tmp3, pos);
            dif = add_scl(dif, halfaxis, -x2);
            dif[j] += s2[j] * x1;
            let dd = dot(dif, dif);
            let c1 = s1c * 3 + s2c;
            if dd < bestdist - MINVAL {
                bestdist = dd;
                bestsegmentpos = x2;
                bestboxpos = x1;
                let c2 = c1 / 6;
                clcorner = i + (1 << j) * c2;
                cledge = j as i32;
                cltype = c1;
            }
        }
    }
    if cltype == -4 {
        return Vec::new();
    }
    let mut skip = false;
    if cltype >= 0 && cltype / 3 != 1 {
        let mut c1 = axisdir ^ clcorner;
        if c1 == 0 || c1 == 7 {
            skip = true;
        } else {
            let (mul, de, dp);
            if c1 == 1 || c1 == 2 || c1 == 4 {
                mul = 1.0;
                de = 1.0 - bestsegmentpos;
                dp = 1.0 + bestsegmentpos;
            } else {
                mul = -1.0;
                c1 = 7 - c1;
                dp = 1.0 - bestsegmentpos;
                de = 1.0 + bestsegmentpos;
            }
            let (ax, ax1, ax2) = match c1 {
                1 => (0, 1, 2),
                2 => (1, 2, 0),
                _ => (2, 0, 1),
            };
            if axis[ax] * axis[ax] > 0.5 {
                secondpos = de;
                let e1 = 2.0 * s2[ax] / halfaxis[ax].abs();
                if e1 < secondpos {
                    secondpos = e1;
                }
                secondpos *= mul;
            } else {
                secondpos = dp;
                let e1 = 2.0 * s2[ax1] / halfaxis[ax1].abs();
                if e1 < secondpos {
                    secondpos = e1;
                }
                let e1 = 2.0 * s2[ax2] / halfaxis[ax2].abs();
                if e1 < secondpos {
                    secondpos = e1;
                }
                secondpos *= -mul;
            }
        }
    } else if cltype >= 0 && cltype / 3 == 1 {
        let mut c1 = axisdir ^ clcorner;
        c1 &= 7 - (1 << cledge);
        if c1 != 1 && c1 != 2 && c1 != 4 {
            skip = true;
        } else {
            let (mut ax1, mut ax2) = match cledge {
                0 => (1, 2),
                1 => (2, 0),
                _ => (0, 1),
            };
            let ax = cledge as usize;
            if axis[ax1].abs() > axis[ax2].abs() {
                ax1 = ax2;
            }
            ax2 = 3 - ax - ax1;
            let mul;
            if c1 & (1 << ax2) != 0 {
                mul = 1.0;
                secondpos = 1.0 - bestsegmentpos;
            } else {
                mul = -1.0;
                secondpos = 1.0 + bestsegmentpos;
            }
            let e1 = 2.0 * s2[ax2] / halfaxis[ax2].abs();
            if e1 < secondpos {
                secondpos = e1;
            }
            let e2 = if ((axisdir & (1 << ax)) != 0) == ((c1 & (1 << ax2)) != 0) {
                1.0 - bestboxpos
            } else {
                1.0 + bestboxpos
            };
            let e1 = s2[ax] * e2 / halfaxis[ax].abs();
            if e1 < secondpos {
                secondpos = e1;
            }
            secondpos *= mul;
        }
    } else if cltype < 0 {
        if clface == -1 {
            skip = true;
        } else {
            let mul = if cltype == -3 { 1.0 } else { -1.0 };
            secondpos = 2.0;
            let tmp1 = add_scl(pos, halfaxis, -mul);
            for i in 0..3 {
                if i as i32 != clface {
                    let e1 = (s2[i] - tmp1[i]) / halfaxis[i] * mul;
                    if e1 > 0.0 && e1 < secondpos {
                        secondpos = e1;
                    }
                    let e1 = (-s2[i] - tmp1[i]) / halfaxis[i] * mul;
                    if e1 > 0.0 && e1 < secondpos {
                        secondpos = e1;
                    }
                }
            }
            secondpos *= mul;
        }
    }
    if skip {
        secondpos = -4.0;
    }
    let mut out = Vec::new();
    let p = add(mat_vec(m2, add_scl(pos, halfaxis, bestsegmentpos)), p2);
    out.extend(sphere_box(margin, p, s1, p2, m2, s2));
    if secondpos > -3.0 {
        let p = add(
            mat_vec(m2, add_scl(pos, halfaxis, secondpos + bestsegmentpos)),
            p2,
        );
        out.extend(sphere_box(margin, p, s1, p2, m2, s2));
    }
    out
}

pub(super) fn clip_half_plane(poly: &[V3], coord: usize, sign: f64, limit: f64) -> Vec<V3> {
    let d: Vec<f64> = poly.iter().map(|p| sign * p[coord] - limit).collect();
    if d.iter().all(|x| *x <= 0.0) {
        return poly.to_vec();
    }
    let n = poly.len();
    let mut out = Vec::new();
    for k in 0..n {
        let k1 = if k + 1 == n { 0 } else { k + 1 };
        let (dp, dq) = (d[k], d[k1]);
        if dp <= 0.0 && out.len() < 12 {
            out.push(poly[k]);
        }
        if ((dp < 0.0 && dq > 0.0) || (dp > 0.0 && dq < 0.0)) && out.len() < 12 {
            let t = dp / (dp - dq);
            let (p, q) = (poly[k], poly[k1]);
            out.push([
                p[0] + t * (q[0] - p[0]),
                p[1] + t * (q[1] - p[1]),
                p[2] + t * (q[2] - p[2]),
            ]);
        }
    }
    out
}

#[allow(clippy::too_many_lines)]
fn box_box(
    margin: f64,
    pos1: V3,
    mat1: &M3,
    size1: V3,
    pos2: V3,
    mat2: &M3,
    size2: V3,
) -> Vec<Pre> {
    const SEPEPS: f64 = 1e-13;
    const PAREPS: f64 = 1e-16;
    const SGNEPS: f64 = 1e-9;
    const DUPEPS: f64 = 1e-14;
    const EDGEBIAS: f64 = 1e-6;
    let pos21 = mat_t_vec(mat1, sub(pos2, pos1));
    let pos12 = mat_t_vec(mat2, sub(pos1, pos2));
    let rot = mat_t_mul(mat1, mat2);
    let rotabs = rot.map(f64::abs);
    let septol =
        margin + SEPEPS * (size1[0] + size1[1] + size1[2] + size2[0] + size2[1] + size2[2]);
    let mut sep_best = f64::MIN;
    let mut code: i32 = -1;
    for i in 0..3 {
        let r2 =
            rotabs[3 * i] * size2[0] + rotabs[3 * i + 1] * size2[1] + rotabs[3 * i + 2] * size2[2];
        let sep = pos21[i].abs() - size1[i] - r2;
        if sep > septol {
            return Vec::new();
        }
        if sep > sep_best {
            sep_best = sep;
            code = i as i32;
        }
    }
    for j in 0..3 {
        let r1 = rotabs[j] * size1[0] + rotabs[3 + j] * size1[1] + rotabs[6 + j] * size1[2];
        let sep = pos12[j].abs() - size2[j] - r1;
        if sep > septol {
            return Vec::new();
        }
        if sep > sep_best {
            sep_best = sep;
            code = 3 + j as i32;
        }
    }
    let sep_face = sep_best;
    let code_face = code;
    for i in 0..3 {
        for j in 0..3 {
            let (i1, i2) = ((i + 1) % 3, (i + 2) % 3);
            let mut ax1 = -rot[3 * i2 + j];
            let mut ax2 = rot[3 * i1 + j];
            let n2 = ax1 * ax1 + ax2 * ax2;
            if n2 < PAREPS {
                continue;
            }
            let inv = 1.0 / n2.sqrt();
            ax1 *= inv;
            ax2 *= inv;
            let r1 = size1[i1] * ax1.abs() + size1[i2] * ax2.abs();
            let (j1, j2) = ((j + 1) % 3, (j + 2) % 3);
            let a21 = ax1 * rot[3 * i1 + j1] + ax2 * rot[3 * i2 + j1];
            let a22 = ax1 * rot[3 * i1 + j2] + ax2 * rot[3 * i2 + j2];
            let r2 = size2[j1] * a21.abs() + size2[j2] * a22.abs();
            let sep = (ax1 * pos21[i1] + ax2 * pos21[i2]).abs() - r1 - r2;
            if sep > septol {
                return Vec::new();
            }
            if sep - EDGEBIAS * sep.abs() > sep_best && sep > sep_face {
                sep_best = sep;
                code = 6 + 3 * i as i32 + j as i32;
            }
        }
    }
    if code < 0 {
        return Vec::new();
    }
    let edge_axis = |code: i32| {
        let i = ((code - 6) / 3) as usize;
        let j = ((code - 6) % 3) as usize;
        let (i1, i2) = ((i + 1) % 3, (i + 2) % 3);
        let mut a = [0.0; 3];
        a[i1] = -rot[3 * i2 + j];
        a[i2] = rot[3 * i1 + j];
        normalize(&mut a);
        a
    };
    if code >= 6 {
        let axis = edge_axis(code);
        let face_dot = if code_face < 3 {
            axis[code_face as usize].abs()
        } else {
            let f = (code_face - 3) as usize;
            (axis[0] * rot[f] + axis[1] * rot[3 + f] + axis[2] * rot[6 + f]).abs()
        };
        if face_dot > 0.99 && sep_best < sep_face + 0.05 * sep_face.abs() + MINVAL {
            code = code_face;
        }
    }
    if code >= 6 {
        let i = ((code - 6) / 3) as usize;
        let j = ((code - 6) % 3) as usize;
        let (i1, i2) = ((i + 1) % 3, (i + 2) % 3);
        let (j1, j2) = ((j + 1) % 3, (j + 2) % 3);
        let mut axis = edge_axis(code);
        if dot(axis, pos21) < 0.0 {
            axis = scl(axis, -1.0);
        }
        let a2 = [
            axis[0] * rot[0] + axis[1] * rot[3] + axis[2] * rot[6],
            axis[0] * rot[1] + axis[1] * rot[4] + axis[2] * rot[7],
            axis[0] * rot[2] + axis[1] * rot[5] + axis[2] * rot[8],
        ];
        let mut amb1: Option<usize> = None;
        let mut amb2: Option<usize> = None;
        if axis[i1].abs() < SGNEPS {
            amb1 = Some(i1);
        } else if axis[i2].abs() < SGNEPS {
            amb1 = Some(i2);
        }
        if a2[j1].abs() < SGNEPS {
            amb2 = Some(j1);
        } else if a2[j2].abs() < SGNEPS {
            amb2 = Some(j2);
        }
        let d2 = [rot[j], rot[3 + j], rot[6 + j]];
        let b = d2[i];
        let denom = 1.0 - b * b;
        let mut w1 = [0.0; 3];
        let mut w2 = [0.0; 3];
        let mut best = f64::MAX;
        for v1 in 0..if amb1.is_some() { 2 } else { 1 } {
            for v2 in 0..if amb2.is_some() { 2 } else { 1 } {
                let mut c1 = [0.0; 3];
                c1[i1] = if axis[i1] >= 0.0 {
                    size1[i1]
                } else {
                    -size1[i1]
                };
                c1[i2] = if axis[i2] >= 0.0 {
                    size1[i2]
                } else {
                    -size1[i2]
                };
                if let Some(a) = amb1
                    && v1 == 1
                {
                    c1[a] = -c1[a];
                }
                let mut cc = [0.0; 3];
                cc[j1] = if a2[j1] >= 0.0 { -size2[j1] } else { size2[j1] };
                cc[j2] = if a2[j2] >= 0.0 { -size2[j2] } else { size2[j2] };
                if let Some(a) = amb2
                    && v2 == 1
                {
                    cc[a] = -cc[a];
                }
                let c2 = add(mat_vec(&rot, cc), pos21);
                let e = sub(c2, c1);
                let d1e = e[i];
                let d2e = dot(d2, e);
                let mut s = if denom < MINVAL {
                    0.0
                } else {
                    (d1e - b * d2e) / denom
                };
                s = s.clamp(-size1[i], size1[i]);
                let t = (b * s - d2e).clamp(-size2[j], size2[j]);
                let s = (d1e + b * t).clamp(-size1[i], size1[i]);
                let mut p1 = c1;
                p1[i] += s;
                let p2 = add_scl(c2, d2, t);
                let g = sub(p2, p1);
                let g2 = dot(g, g);
                if g2 < best {
                    best = g2;
                    w1 = p1;
                    w2 = p2;
                }
            }
        }
        let dist = dot(sub(w2, w1), axis);
        if dist > septol {
            return Vec::new();
        }
        let mid = scl(add(w1, w2), 0.5);
        return vec![Pre {
            dist,
            pos: add(mat_vec(mat1, mid), pos1),
            normal: mat_vec(mat1, axis),
            tangent: [0.0; 3],
        }];
    }
    let ref1 = code < 3;
    let a = if ref1 {
        code as usize
    } else {
        (code - 3) as usize
    };
    let (sizeref, sizeinc, posref, matref, posoi) = if ref1 {
        (size1, size2, pos1, mat1, pos21)
    } else {
        (size2, size1, pos2, mat2, pos12)
    };
    let rinc: M3 = if ref1 {
        rot
    } else {
        [
            rot[0], rot[3], rot[6], rot[1], rot[4], rot[7], rot[2], rot[5], rot[8],
        ]
    };
    let sgn = if posoi[a] >= 0.0 { 1.0 } else { -1.0 };
    let mut binc = 0;
    for k in 1..3 {
        if rinc[3 * a + k].abs() > rinc[3 * a + binc].abs() {
            binc = k;
        }
    }
    let tinc = if sgn * rinc[3 * a + binc] > 0.0 {
        -1.0
    } else {
        1.0
    };
    let (ax, ay) = ((a + 1) % 3, (a + 2) % 3);
    let (bu, bv) = ((binc + 1) % 3, (binc + 2) % 3);
    let mut cx = [0.0; 3];
    let mut du = [0.0; 3];
    let mut dv = [0.0; 3];
    for r in 0..3 {
        let c = match r {
            0 => ax,
            1 => ay,
            _ => a,
        };
        cx[r] = posoi[c] + tinc * sizeinc[binc] * rinc[3 * c + binc];
        du[r] = sizeinc[bu] * rinc[3 * c + bu];
        dv[r] = sizeinc[bv] * rinc[3 * c + bv];
    }
    cx[2] = sgn * cx[2] - sizeref[a];
    du[2] *= sgn;
    dv[2] *= sgn;
    let mut poly: Vec<V3> = [[1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]]
        .iter()
        .map(|&[su, sv]| {
            [
                cx[0] + su * du[0] + sv * dv[0],
                cx[1] + su * du[1] + sv * dv[1],
                cx[2] + su * du[2] + sv * dv[2],
            ]
        })
        .collect();
    poly = clip_half_plane(&poly, 0, 1.0, sizeref[ax]);
    poly = clip_half_plane(&poly, 0, -1.0, sizeref[ax]);
    poly = clip_half_plane(&poly, 1, 1.0, sizeref[ay]);
    poly = clip_half_plane(&poly, 1, -1.0, sizeref[ay]);
    let dupe2 = DUPEPS * (sizeref[ax] * sizeref[ax] + sizeref[ay] * sizeref[ay]);
    let mut accepted: Vec<V3> = Vec::new();
    for v in poly {
        if v[2] > margin {
            continue;
        }
        if accepted
            .iter()
            .any(|q| (q[0] - v[0]).powi(2) + (q[1] - v[1]).powi(2) < dupe2)
        {
            continue;
        }
        accepted.push(v);
    }
    let nsign = if ref1 { sgn } else { -sgn };
    let normal = scl(col(matref, a), nsign);
    accepted
        .into_iter()
        .map(|v| {
            let mut posc = [0.0; 3];
            posc[ax] = v[0];
            posc[ay] = v[1];
            posc[a] = sgn * (sizeref[a] + 0.5 * v[2]);
            Pre {
                dist: v[2],
                pos: add(mat_vec(matref, posc), posref),
                normal,
                tangent: [0.0; 3],
            }
        })
        .collect()
}

/// A geom as the convex collider sees it (`mjc_initCCDObj`).
pub(super) fn ccd_obj<'a>(m: &'a Model, d: &Data, g: usize, margin: f64) -> Obj<'a> {
    let geom = &m.geoms[g];
    let mut obj = Obj::new(
        geom.ty,
        geom.size,
        d.geom_xpos[g],
        d.geom_xmat[g],
        margin,
        geom.mesh.as_deref(),
    );
    if let Some(hf) = &geom.hfield {
        obj.size = hf.sizes();
        obj.hfield_nrow = hf.nrow;
        obj.hfield_ncol = hf.ncol;
        obj.hfield_data = Some(&hf.elevation);
    }
    obj
}

/// `mjc_penetration` with MuJoCo's tolerance and iteration cap; the flag
/// is set when a height-field prism's contact was rejected.
fn penetrate_sub<'a>(
    m: &Model,
    o1: &mut Obj<'a>,
    o2: &mut Obj<'a>,
    ncon: usize,
    margin: f64,
) -> (Vec<Pre>, bool) {
    let (tolerance, iterations) = (m.opt.ccd_tolerance, m.opt.ccd_iterations);
    let (found, rejected) = if m.opt.nativeccd {
        gjk::penetration(tolerance, iterations, o1, o2, ncon, margin)
    } else {
        let con = super::libccd::penetration(tolerance, iterations, o1, o2, margin);
        (con.into_iter().collect(), false)
    };
    let con = found
        .into_iter()
        .map(|c| Pre {
            dist: c.dist,
            pos: c.pos,
            normal: c.normal,
            tangent: [0.0; 3],
        })
        .collect();
    (con, rejected)
}

/// `mjc_penetration` between objects neither of which is a prism.
fn penetrate<'a>(
    m: &Model,
    o1: &mut Obj<'a>,
    o2: &mut Obj<'a>,
    ncon: usize,
    margin: f64,
) -> Vec<Pre> {
    penetrate_sub(m, o1, o2, ncon, margin).0
}

/// `mjc_maxContacts`: how many contacts one pass of the collider gives a
/// pair of these types.
fn max_contacts(m: &Model, t1: GeomType, t2: GeomType) -> usize {
    if !m.opt.nativeccd {
        return 1;
    }
    if t1 == GeomType::Box && t2 == GeomType::Box {
        return 8;
    }
    if !m.opt.multiccd {
        return 1;
    }
    let hasface = |t: GeomType| {
        matches!(
            t,
            GeomType::Box | GeomType::Mesh | GeomType::Cylinder | GeomType::HField
        )
    };
    let hasedge = |t: GeomType| t == GeomType::Capsule;
    if hasface(t1) && hasface(t2) {
        return 4;
    }
    if (hasedge(t1) && hasface(t2)) || (hasface(t1) && hasedge(t2)) || (hasedge(t1) && hasedge(t2))
    {
        return 2;
    }
    1
}

/// One convex piece against another (`mjc_SubConvex`): GJK and EPA once,
/// clipping faces and edges for several contacts where the pair has
/// them. `sub_g1`, when not negative, picks a prism of height field `g1`.
/// A pair that only ever gets one contact from a pass, and is not round,
/// gets four more looks with both geoms turned a milliradian about the
/// contact. The flag is set when a prism's contact was rejected.
fn sub_convex(
    m: &Model,
    d: &Data,
    margin: f64,
    g1: usize,
    sub_g1: i32,
    g2: usize,
) -> (Vec<Pre>, bool) {
    let mut o1 = ccd_obj(m, d, g1, margin);
    let mut o2 = ccd_obj(m, d, g2, margin);
    if sub_g1 >= 0 && o1.ty == GeomType::HField {
        nonconvex::init_hfield_prism(&mut o1, sub_g1);
    }
    let max_contacts = max_contacts(m, o1.ty, o2.ty);
    let (mut con, rejected) = penetrate_sub(m, &mut o1, &mut o2, max_contacts, margin);
    // libccd's normals are made the smooth geoms' own.
    if !m.opt.nativeccd {
        for c in &mut con {
            fix_normal(m, d, c, Some(g1), Some(g2));
        }
    }
    let round = |t: GeomType| matches!(t, GeomType::Ellipsoid | GeomType::Sphere);
    if max_contacts > 1 || round(o1.ty) || round(o2.ty) || sub_g1 >= 0 {
        return (con, rejected);
    }
    if con.len() == 1 && m.opt.multiccd {
        let mut frame = [0.0; 9];
        frame[..3].copy_from_slice(&con[0].normal);
        make_frame(&mut frame);
        let tolerance = 1e-3 * m.geoms[g1].rbound.min(m.geoms[g2].rbound);
        let axes = [
            [frame[3], frame[4], frame[5]],
            [frame[6], frame[7], frame[8]],
        ];
        for axis in axes {
            for angle in [-1e-3, 1e-3] {
                let rot = quat_to_mat(axis_angle_quat(axis, angle));
                let origin = con[0].pos;
                rotate_frame(origin, &rot, &mut o1.mat, &mut o1.pos);
                let inv = [
                    rot[0], rot[3], rot[6], rot[1], rot[4], rot[7], rot[2], rot[5], rot[8],
                ];
                rotate_frame(origin, &inv, &mut o2.mat, &mut o2.pos);
                let mut found = penetrate(m, &mut o1, &mut o2, 1, margin);
                if !m.opt.nativeccd {
                    for c in &mut found {
                        fix_normal(m, d, c, Some(g1), Some(g2));
                    }
                }
                if let Some(c) = found.first()
                    && con.iter().all(|p| norm(sub(p.pos, c.pos)) > tolerance)
                {
                    con.push(Pre {
                        dist: con[0].dist,
                        ..*c
                    });
                }
                o1.pos = d.geom_xpos[g1];
                o1.mat = d.geom_xmat[g1];
                o2.pos = d.geom_xpos[g2];
                o2.mat = d.geom_xmat[g2];
            }
        }
    }
    (con, rejected)
}

/// Any other convex pair (`mjc_Convex`).
fn convex(m: &Model, d: &Data, margin: f64, g1: usize, g2: usize) -> Vec<Pre> {
    sub_convex(m, d, margin, g1, -1, g2).0
}

/// MuJoCo's `mju_rotateFrame`: turn a frame by `rot` about `origin`.
fn rotate_frame(origin: V3, rot: &M3, xmat: &mut M3, xpos: &mut V3) {
    *xmat = mat_mul(rot, xmat);
    let rel = sub(origin, *xpos);
    let v = sub(mat_vec(rot, rel), rel);
    *xpos = sub(*xpos, v);
}

/// `mjc_hfieldSubgridGeom`: the cells of height field `g1` under geom
/// `g2`, and the geom's lowest point in the field's frame.
fn hfield_subgrid_geom(
    m: &Model,
    d: &Data,
    g1: usize,
    g2: usize,
    margin: f64,
) -> Option<(usize, usize, usize, usize, f64)> {
    let hf = m.geoms[g1].hfield.as_ref()?;
    let size = hf.sizes();
    let (pos1, mat1) = (d.geom_xpos[g1], &d.geom_xmat[g1]);
    let (pos2, mat2) = (d.geom_xpos[g2], &d.geom_xmat[g2]);
    let local_pos = mat_t_vec(mat1, sub(pos2, pos1));
    let r = m.geoms[g2].rbound + margin;
    if size[0] < local_pos[0] - r
        || -size[0] > local_pos[0] + r
        || size[1] < local_pos[1] - r
        || -size[1] > local_pos[1] + r
        || size[2] < local_pos[2] - r
        || -size[3] > local_pos[2] + r
    {
        return None;
    }
    let mut aamm = [0.0; 6];
    if m.geoms[g2].ty == GeomType::Sphere {
        // A sphere's box is exact without asking its support.
        let sr = m.geoms[g2].size[0];
        for i in 0..3 {
            aamm[i] = local_pos[i] - sr - margin;
            aamm[i + 3] = local_pos[i] + sr + margin;
        }
    } else {
        let mut o2 = ccd_obj(m, d, g2, 0.0);
        o2.mat = mat_t_mul(mat1, mat2);
        o2.pos = local_pos;
        let mut dir = [0.0; 3];
        for i in 0..3 {
            dir[i] = 1.0;
            aamm[i + 3] = o2.support(dir)[i] + margin;
            dir[i] = -1.0;
            aamm[i] = o2.support(dir)[i] - margin;
            dir[i] = 0.0;
        }
    }
    let (rmin, rmax, cmin, cmax) =
        nonconvex::hfield_bounds_to_subgrid(size, hf.nrow, hf.ncol, &aamm)?;
    Some((rmin, rmax, cmin, cmax, aamm[2]))
}

/// `mjc_dedupePreContact` on two contacts.
fn dedupe_pre(a: &mut Pre, b: &Pre, tol2: f64, adjacent: bool) -> bool {
    let mut t = (a.dist, a.pos, a.normal);
    if !nonconvex::dedupe_pre_contact(&mut t, &(b.dist, b.pos, b.normal), tol2, adjacent) {
        return false;
    }
    (a.dist, a.pos, a.normal) = t;
    true
}

/// What the collision driver does with the contacts of a height field's
/// prisms against one geom or element, the prisms in increasing order:
/// when every penetrating prism rejected its contact the deepest
/// uncorrected one is kept (`resolveRejectedPreContacts`); contacts shared
/// with a neighbouring prism are merged (`dedupeHFieldContacts`, which
/// looks only at the earlier prisms that can share an edge or a vertex);
/// and more than `mjMAXCONPAIR` are thinned to the deepest and then the
/// farthest from those chosen (`filterPreContacts`).
fn hfield_merge(mut runs: Vec<(i32, Vec<Pre>, bool)>, nc: usize, tol2: f64) -> Vec<Pre> {
    let mut count = hfield_resolve(&mut runs);
    if count > 1 {
        count = hfield_dedupe(&mut runs, nc, tol2);
    }
    let all: Vec<Pre> = runs.into_iter().flat_map(|r| r.1).collect();
    if count <= gjk::MAXCONPAIR {
        return all;
    }
    let selected = hfield_cap_select(&all);
    all.into_iter()
        .zip(selected)
        .filter(|(_, s)| *s)
        .map(|(c, _)| c)
        .collect()
}

/// `resolveRejectedPreContacts` over one geom's or element's prisms: the
/// rejected fallbacks go, but for the deepest when nothing else is left;
/// the number of contacts.
fn hfield_resolve(runs: &mut [(i32, Vec<Pre>, bool)]) -> usize {
    let mut count = 0;
    let mut best_rej: Option<usize> = None;
    let mut best_rej_dist = 1e10;
    for (j, run) in runs.iter_mut().enumerate() {
        if run.2 {
            let dist = run.1[0].dist;
            if best_rej.is_none() || dist < best_rej_dist {
                best_rej = Some(j);
                best_rej_dist = dist;
            }
            run.1.truncate(1);
        } else {
            count += run.1.len();
        }
    }
    for (j, run) in runs.iter_mut().enumerate() {
        if run.2 && !(count == 0 && best_rej == Some(j)) {
            run.1.clear();
        }
    }
    if count == 0 && best_rej.is_some() {
        count = 1;
    }
    count
}

/// `dedupeHFieldContacts` over prisms in increasing order: a contact
/// shared with an earlier prism that can share an edge or a vertex is
/// merged into it; the number left.
fn hfield_dedupe(runs: &mut [(i32, Vec<Pre>, bool)], nc: usize, tol2: f64) -> usize {
    let mut count = 0;
    {
        let id = |r: i32, c: i32, tri: usize| {
            nonconvex::hfield_prism_id(r as usize, c as usize, tri, nc)
        };
        let nci = nc as i32;
        let (mut prev, mut curr) = (0usize, 0usize);
        for k in 0..runs.len() {
            if runs[k].1.is_empty() {
                continue;
            }
            let (r, c, tri) = nonconvex::hfield_prism_coords(runs[k].0, nc);
            let c_lo = if c > 0 { c - 1 } else { 0 };
            let c_hi = if c + (tri as i32) < nci {
                c + tri as i32
            } else {
                nci - 1
            };
            let mut prev_max = -1;
            if r > 0 {
                let prev_min = id(r - 1, c_lo, 0);
                prev_max = id(r - 1, c_hi, 1);
                while prev < k && runs[prev].0 < prev_min {
                    prev += 1;
                }
            }
            let curr_min = id(r, c_lo, 0);
            while curr < k && runs[curr].0 < curr_min {
                curr += 1;
            }
            let con = std::mem::take(&mut runs[k].1);
            let mut kept: Vec<Pre> = Vec::with_capacity(con.len());
            for b in &con {
                let mut dup = kept.iter_mut().any(|a| dedupe_pre(a, b, tol2, true));
                let mut p = prev;
                while !dup && p < k && runs[p].0 <= prev_max {
                    dup = runs[p].1.iter_mut().any(|a| dedupe_pre(a, b, tol2, true));
                    p += 1;
                }
                let mut p = curr;
                while !dup && p < k {
                    dup = runs[p].1.iter_mut().any(|a| dedupe_pre(a, b, tol2, true));
                    p += 1;
                }
                if !dup {
                    kept.push(*b);
                }
            }
            count += kept.len();
            runs[k].1 = kept;
        }
    }
    count
}

/// `filterPreContacts`' choice of `MAXCONPAIR` contacts: the deepest
/// first, then greedily the one farthest from all chosen.
fn hfield_cap_select(all: &[Pre]) -> Vec<bool> {
    let mut selected = vec![false; all.len()];
    let mut min_dist = vec![1e10; all.len()];
    let mut best: Option<usize> = None;
    let mut bestdist = -1e10;
    for (i, c) in all.iter().enumerate() {
        if -c.dist > bestdist {
            bestdist = -c.dist;
            best = Some(i);
        }
    }
    let mut nselected = 0;
    while nselected < gjk::MAXCONPAIR {
        let Some(bi) = best else { break };
        selected[bi] = true;
        let bestpos = all[bi].pos;
        let mut nextbest = None;
        let mut nextbestdist = -1.0;
        for (i, c) in all.iter().enumerate() {
            if selected[i] {
                continue;
            }
            let dx = c.pos[0] - bestpos[0];
            let dy = c.pos[1] - bestpos[1];
            let dz = c.pos[2] - bestpos[2];
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 < min_dist[i] {
                min_dist[i] = d2;
            }
            if min_dist[i] > nextbestdist {
                nextbestdist = min_dist[i];
                nextbest = Some(i);
            }
        }
        nselected += 1;
        best = nextbest;
    }
    selected
}

/// A convex geom against a height field, as the collision driver does it
/// (`pushHFieldPrisms`): the geom's box in the field's frame picks the
/// cells under it, and each cell triangle that reaches up to the geom
/// collides with it on its own as a prism down to the field's base
/// (`mjc_SubConvex`); the prisms' contacts are then merged.
fn convex_hfield(m: &Model, d: &Data, margin: f64, g1: usize, g2: usize) -> Vec<Pre> {
    let Some(hf) = &m.geoms[g1].hfield else {
        return Vec::new();
    };
    let Some((rmin, rmax, cmin, cmax, zmin)) = hfield_subgrid_geom(m, d, g1, g2, margin) else {
        return Vec::new();
    };
    let ncol = hf.ncol;
    let size2 = hf.sizes()[2];
    let mut runs = Vec::new();
    for r in rmin..rmax {
        for c in cmin..cmax {
            let mask = nonconvex::hfield_cell_mask(&hf.elevation, ncol, size2, r, c, zmin);
            for tri in 0..2 {
                if mask & (1 << tri) == 0 {
                    continue;
                }
                let prism = nonconvex::hfield_prism_id(r, c, tri, ncol - 1);
                let (con, rejected) = sub_convex(m, d, margin, g1, prism, g2);
                runs.push((prism, con, rejected));
            }
        }
    }
    let tol2 = nonconvex::dedupe_tol2(m.geoms[g1].rbound, m.geoms[g2].rbound);
    hfield_merge(runs, ncol - 1, tol2)
}

/// `mjc_ConvexHField` itself, which `mj_geomDistance` calls: as
/// [`convex_hfield`], but each prism's contacts are merged into all those
/// kept so far and the list stops at `mjMAXCONPAIR`.
fn convex_hfield_table(m: &Model, d: &Data, margin: f64, g1: usize, g2: usize) -> Vec<Pre> {
    let Some(hf) = &m.geoms[g1].hfield else {
        return Vec::new();
    };
    let Some((rmin, rmax, cmin, cmax, zmin)) = hfield_subgrid_geom(m, d, g1, g2, margin) else {
        return Vec::new();
    };
    let ncol = hf.ncol;
    let nc = ncol - 1;
    let size2 = hf.sizes()[2];
    let tol2 = nonconvex::dedupe_tol2(m.geoms[g1].rbound, m.geoms[g2].rbound);
    let mut con: Vec<Pre> = Vec::new();
    let mut conprism: Vec<i32> = Vec::new();
    let mut best_rej: Option<Pre> = None;
    'rows: for r in rmin..rmax {
        for c in cmin..cmax {
            let mask = nonconvex::hfield_cell_mask(&hf.elevation, ncol, size2, r, c, zmin);
            for tri in 0..2 {
                if con.len() >= gjk::MAXCONPAIR {
                    break 'rows;
                }
                if mask & (1 << tri) == 0 {
                    continue;
                }
                let prism = nonconvex::hfield_prism_id(r, c, tri, nc);
                let (tmp, rejected) = sub_convex(m, d, margin, g1, prism, g2);
                if rejected {
                    if best_rej.is_none_or(|b| tmp[0].dist < b.dist) {
                        best_rej = Some(tmp[0]);
                    }
                    continue;
                }
                for t in &tmp {
                    if con.len() >= gjk::MAXCONPAIR {
                        break;
                    }
                    let mut dup = false;
                    for j in 0..con.len() {
                        if dup {
                            break;
                        }
                        let adjacent = nonconvex::hfield_prisms_adjacent(nc, conprism[j], prism);
                        dup = dedupe_pre(&mut con[j], t, tol2, adjacent);
                    }
                    if !dup {
                        conprism.push(prism);
                        con.push(*t);
                    }
                }
            }
        }
    }
    if con.is_empty()
        && let Some(b) = best_rej
    {
        con.push(b);
    }
    con
}

/// `area4f`: the area of quadrilateral (a, b, c, d) of polygon `idx`.
fn area4f(hull: &[[f32; 3]], idx: &[usize], a: usize, b: usize, c: usize, d: usize) -> f64 {
    let sub3f = |p: [f32; 3], q: [f32; 3]| {
        [
            p[0] as f64 - q[0] as f64,
            p[1] as f64 - q[1] as f64,
            p[2] as f64 - q[2] as f64,
        ]
    };
    let ca = sub3f(hull[idx[a]], hull[idx[c]]);
    let db = sub3f(hull[idx[b]], hull[idx[d]]);
    norm(cross(ca, db)) / 2.0
}

/// `hull4f`: prunes a convex polygon to a quadrilateral of largest area
/// that keeps vertex `a`; returns the places in the polygon and how many.
fn hull4f(hull: &[[f32; 3]], idx: &[usize], a: usize) -> ([usize; 4], usize) {
    let nhull = idx.len();
    let (mut b, mut c, mut d) = ((a + 1) % nhull, (a + 2) % nhull, (a + 3) % nhull);
    let mut res = [a, b, c, d];
    if nhull <= 4 {
        return (res, nhull);
    }
    let mut m = area4f(hull, idx, a, b, c, d);
    loop {
        let d_next = (d + 1) % nhull;
        let m_next = area4f(hull, idx, a, b, c, d_next);
        if m_next <= m {
            break;
        }
        d = d_next;
        m = m_next;
        res = [a, b, c, d];
        loop {
            let c_next = (c + 1) % nhull;
            let m_next = area4f(hull, idx, a, b, c_next, d);
            if m_next <= m {
                break;
            }
            c = c_next;
            m = m_next;
            res = [a, b, c, d];
        }
        loop {
            let b_next = (b + 1) % nhull;
            let m_next = area4f(hull, idx, a, b_next, c, d);
            if m_next <= m {
                break;
            }
            b = b_next;
            m = m_next;
            res = [a, b, c, d];
        }
    }
    (res, 4)
}

/// Plane against an ellipsoid or a mesh (`mjc_PlaneConvex`): the deepest
/// point, and for a mesh up to three more corners of the hull polygon at
/// that point that faces the plane most squarely.
fn plane_convex(m: &Model, d: &Data, margin: f64, g1: usize, g2: usize) -> Vec<Pre> {
    let (pos1, mat1) = (d.geom_xpos[g1], &d.geom_xmat[g1]);
    let (pos2, mat2) = (d.geom_xpos[g2], &d.geom_xmat[g2]);
    let normal = [mat1[2], mat1[5], mat1[8]];
    let mut obj = ccd_obj(m, d, g2, 0.0);
    let dir = [-mat1[2], -mat1[5], -mat1[8]];
    let v = obj.support(dir);
    let dist = dot(normal, sub(v, pos1));
    if dist > margin {
        return Vec::new();
    }
    // The support point, the deepest, is always the first contact.
    let mut out = vec![Pre {
        dist,
        pos: add_scl(v, normal, -dist / 2.0),
        normal,
        tangent: [0.0; 3],
    }];
    let Some(mesh) = m.geoms[g2].mesh.as_deref() else {
        return out;
    };
    if mesh.polyvert.is_empty() || obj.vertindex < 0 {
        return out;
    }
    let vertindex = obj.vertindex as usize;

    // The polygon at the support vertex whose normal is most against the
    // plane's.
    let mut best_poly = None;
    let mut best_dot = 1.0;
    let local_normal = mat_t_vec(mat2, normal);
    for &idx in &mesh.polymap[vertindex] {
        let pn = mesh.polynormal[idx];
        let ndot = pn[0] * local_normal[0] + pn[1] * local_normal[1] + pn[2] * local_normal[2];
        if ndot < best_dot {
            best_dot = ndot;
            best_poly = Some(idx);
        }
    }
    let Some(best_poly) = best_poly else {
        return out;
    };
    let face = &mesh.polyvert[best_poly];
    let a = face.iter().position(|&i| i == vertindex).unwrap_or(0);

    // At most four of its vertices, the support vertex among them.
    let (indices, n) = hull4f(&mesh.vert, face, a);
    for &i in &indices[1..n] {
        let lv = mesh.vert[face[i]];
        let local_vert = [lv[0] as f64, lv[1] as f64, lv[2] as f64];
        let pnt = add(mat_vec(mat2, local_vert), pos2);
        let vdist = dot(normal, sub(pnt, pos1));
        // Not above the margin, nor above the mesh's centre.
        if vdist > margin || dot(normal, sub(pnt, pos2)) > 0.0 {
            continue;
        }
        out.push(Pre {
            dist: vdist,
            pos: add_scl(pnt, normal, -vdist / 2.0),
            normal,
            tangent: [0.0; 3],
        });
    }
    out
}

/// The smallest distance between two geoms up to `distmax`, and the
/// nearest points (`mj_geomDistance`): pairs MuJoCo collides by GJK —
/// and box pairs — by GJK's distance, the rest by their collider with
/// `distmax` for a margin. The points are zero when nothing is nearer.
pub fn geom_distance(
    m: &Model,
    d: &Data,
    geom1: usize,
    geom2: usize,
    distmax: f64,
) -> (f64, [f64; 6]) {
    use GeomType::*;
    let flip = m.geoms[geom1].ty > m.geoms[geom2].ty;
    let (g1, g2) = if flip { (geom2, geom1) } else { (geom1, geom2) };
    let (t1, t2) = (m.geoms[g1].ty, m.geoms[g2].ty);
    let mut fromto = [0.0; 6];
    if matches!(
        (t1, t2),
        (Plane, Plane) | (Plane, HField) | (HField, HField)
    ) {
        return (distmax, fromto);
    }
    let by_gjk = match (t1, t2) {
        (Box, Box) => true,
        (Plane, _) | (HField, _) => false,
        (Sphere, Sphere | Capsule | Cylinder | Box) => false,
        (Capsule, Capsule | Box) => false,
        _ => true,
    };
    if m.opt.nativeccd && by_gjk {
        let mut o1 = ccd_obj(m, d, geom1, 0.0);
        let mut o2 = ccd_obj(m, d, geom2, 0.0);
        let cfg = gjk::Config {
            max_iterations: m.opt.ccd_iterations,
            tolerance: m.opt.ccd_tolerance,
            max_contacts: 1,
            dist_cutoff: distmax,
        };
        let mut st = gjk::Status::new();
        let dist = gjk::ccd(&cfg, &mut st, &mut o1, &mut o2);
        if st.nx > 0 {
            fromto[..3].copy_from_slice(&st.x1[0]);
            fromto[3..].copy_from_slice(&st.x2[0]);
        }
        return (dist.min(distmax), fromto);
    }
    let mut dist = distmax;
    let found = if t1 == HField {
        convex_hfield_table(m, d, distmax, g1, g2)
    } else {
        collide_pair(m, d, g1, g2, distmax)
    };
    let mut smallest = None;
    for c in &found {
        if c.dist < dist || (c.dist == dist && smallest.is_none()) {
            dist = c.dist;
            smallest = Some(*c);
        }
    }
    if let Some(c) = smallest {
        let sign = if flip { -1.0 } else { 1.0 };
        let from = add_scl(c.pos, c.normal, -0.5 * sign * dist);
        let to = add_scl(c.pos, c.normal, 0.5 * sign * dist);
        fromto = [from[0], from[1], from[2], to[0], to[1], to[2]];
    }
    (dist, fromto)
}

/// A site's volume as a convex object (`mjc_initCCDObjSite`).
pub(super) fn site_obj<'a>(m: &'a Model, d: &Data, s: usize) -> Obj<'a> {
    let (ty, size) = super::sensor::site_zone(&m.sites[s]);
    match &m.sites[s].mesh {
        // In the mesh's frame within the site's.
        Some(mesh) => {
            let xquat = quat_mul(super::smooth::site_xquat(m, d, s), mesh.quat);
            let pos = add(mat_vec(&d.site_xmat[s], mesh.pos), d.site_xpos[s]);
            Obj::new(ty, size, pos, quat_to_mat(xquat), 0.0, Some(mesh))
        }
        None => Obj::new(ty, size, d.site_xpos[s], d.site_xmat[s], 0.0, None),
    }
}

/// `mj_objectDistance`: the smallest distance between two geoms or sites,
/// and the segment between them.
pub fn object_distance(
    m: &Model,
    d: &Data,
    o1: DistObj,
    o2: DistObj,
    distmax: f64,
) -> (f64, [f64; 6]) {
    // A plane against a site: the site's deepest point along the plane's
    // normal (`planeSiteDistance`).
    let plane_site = match (o1, o2) {
        (DistObj::Geom(a), DistObj::Geom(b)) => return geom_distance(m, d, a, b, distmax),
        (DistObj::Geom(g), DistObj::Site(s)) if m.geoms[g].ty == GeomType::Plane => {
            Some((g, s, false))
        }
        (DistObj::Site(s), DistObj::Geom(g)) if m.geoms[g].ty == GeomType::Plane => {
            Some((g, s, true))
        }
        _ => None,
    };
    if let Some((g, s, flip)) = plane_site {
        let mut site = site_obj(m, d, s);
        let mat = d.geom_xmat[g];
        let normal = [mat[2], mat[5], mat[8]];
        let pt = site.support(scl(normal, -1.0));
        let dist = dot(sub(pt, d.geom_xpos[g]), normal);
        if dist >= distmax {
            return (distmax, [0.0; 6]);
        }
        let plane = add_scl(pt, normal, -dist);
        let (a, b) = if flip { (pt, plane) } else { (plane, pt) };
        return (dist, [a[0], a[1], a[2], b[0], b[1], b[2]]);
    }
    let obj = |o: DistObj| match o {
        DistObj::Geom(g) => ccd_obj(m, d, g, 0.0),
        DistObj::Site(s) => site_obj(m, d, s),
    };
    let (mut a, mut b) = (obj(o1), obj(o2));
    let cfg = gjk::Config {
        max_iterations: m.opt.ccd_iterations,
        tolerance: m.opt.ccd_tolerance,
        max_contacts: 1,
        dist_cutoff: distmax,
    };
    let mut st = gjk::Status::new();
    let dist = gjk::ccd(&cfg, &mut st, &mut a, &mut b);
    let mut fromto = [0.0; 6];
    if st.nx > 0 {
        fromto[..3].copy_from_slice(&st.x1[0]);
        fromto[3..].copy_from_slice(&st.x2[0]);
    }
    (if dist < distmax { dist } else { distmax }, fromto)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_plane_cylinder() {
        let i = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let p2 = [
            0.44416713642719896,
            0.23326945163516805,
            0.049339121232384972,
        ];
        let m2 = [
            0.9811378919539242,
            -0.1931950194163328,
            -0.0066423975291556425,
            0.19322357105478874,
            0.98114676587389726,
            0.0039592176032163251,
            0.005752265731652953,
            -0.0051680061839554856,
            0.99997010112854756,
        ];
        for c in plane_cylinder(0.0, [0.0; 3], &i, p2, &m2, [0.08, 0.05, 0.0]) {
            println!(
                "c {:.17e} {:.17e} {:.17e} {:.17e}",
                c.dist, c.pos[0], c.pos[1], c.pos[2]
            );
        }
    }

    /// MuJoCo's capsule-capsule: crossed capsules touch at their axes' nearest
    /// points.
    #[test]
    fn crossed_capsules() {
        let along_x = quat_to_mat(axis_angle_quat(
            [0.0, 1.0, 0.0],
            std::f64::consts::FRAC_PI_2,
        ));
        let along_y = quat_to_mat(axis_angle_quat(
            [1.0, 0.0, 0.0],
            std::f64::consts::FRAC_PI_2,
        ));
        let c = capsule_capsule(
            0.0,
            [0.0; 3],
            &along_x,
            [0.1, 0.5, 0.0],
            [0.0, 0.0, 0.15],
            &along_y,
            [0.1, 0.5, 0.0],
        );
        assert_eq!(c.len(), 1);
        assert!((c[0].dist + 0.05).abs() < 1e-12);
        assert!((c[0].normal[2] - 1.0).abs() < 1e-12);
    }

    /// Two boxes stacked face to face make four contacts at the smaller
    /// face's corners.
    #[test]
    fn stacked_boxes() {
        let i = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let c = box_box(
            0.0,
            [0.0; 3],
            &i,
            [1.0, 1.0, 1.0],
            [0.0, 0.0, 1.4],
            &i,
            [0.5, 0.5, 0.5],
        );
        assert_eq!(c.len(), 4);
        for k in &c {
            assert!((k.dist + 0.1).abs() < 1e-12, "{}", k.dist);
            assert!((k.normal[2] - 1.0).abs() < 1e-12);
        }
    }
}
