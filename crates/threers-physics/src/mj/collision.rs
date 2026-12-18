//! MuJoCo's collision detection (`engine_collision_*.c`): which geom pairs
//! may touch (filters, exclusions, explicit pairs), MuJoCo's own primitive
//! colliders — plane, sphere, capsule, cylinder and box pairs, as it
//! writes them — and GJK/EPA on support functions for every other convex
//! pair. Each contact takes its parameters as `mj_contactParam` mixes them.

use super::constraint::Contact;
use super::gjk::{self, Obj};
use super::math::*;
use super::model::*;
use super::Data;

/// A contact before its parameters: what a collider finds.
#[derive(Debug, Clone, Copy)]
struct Pre {
    dist: f64,
    pos: V3,
    normal: V3,
    tangent: V3,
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
    let collidable: Vec<usize> = (0..nb)
        .filter(|&b| geomnum[b] > 0 && (m.bodies[b].contype | m.bodies[b].conaffinity) != 0)
        .collect();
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
        if sphere_filter(m, d, g1, g2, margin + p.gap) {
            narrow(m, d, g1, g2, Some(ip));
        }
    };
    let mut pairadr = 0;
    for (i, &b1) in collidable.iter().enumerate() {
        for &b2 in &collidable[i + 1..] {
            let signature = (b1 << 16) + b2;
            let start = pairadr;
            let mut merged = false;
            while pairadr < pairs.len() && pairs[pairadr].0 <= signature {
                merged = pairs[pairadr].0 == signature;
                explicit(d, &pairs[pairadr]);
                pairadr += 1;
            }
            if !body_pair_ok(m, b1, b2) {
                continue;
            }
            // Sleepers collide with neither each other nor the world.
            if super::sleep::filtering(m, d) {
                let asleep = |b: usize| d.body_awake[b] == super::sleep::State::Asleep;
                let (w1, w2) = (m.bodies[b1].weldid, m.bodies[b2].weldid);
                if (asleep(b1) && asleep(b2)) || (asleep(b1) && w2 == 0) || (asleep(b2) && w1 == 0)
                {
                    continue;
                }
            }
            for g1 in geomadr[b1]..geomadr[b1] + geomnum[b1] {
                for g2 in geomadr[b2]..geomadr[b2] + geomnum[b2] {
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
                    if !sphere_filter(m, d, g1, g2, margin + a.gap + b.gap) {
                        continue;
                    }
                    narrow(m, d, g1, g2, None);
                }
            }
        }
        // Then the body against each flex (signature `b1 : nbody + f`).
        for fi in 0..m.flexes.len() {
            let signature = (b1 << 16) + nb + fi;
            while pairadr < pairs.len() && pairs[pairadr].0 <= signature {
                explicit(d, &pairs[pairadr]);
                pairadr += 1;
            }
            body_flex(m, d, b1, fi, geomadr[b1], geomnum[b1]);
        }
    }
    for p in &pairs[pairadr..] {
        explicit(d, p);
    }
    flex_flex(m, d);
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
    let before = d.contacts.len();
    if m.bodies[m.bodies[b].weldid].dofnum == 0 {
        for g in geomadr..geomadr + geomnum {
            if m.geoms[g].ty == GeomType::Plane {
                plane_flex(m, d, g, fi);
            }
        }
    }
    // SDF geoms against a cloth (`mj_collideSdfFlex`).
    for g in geomadr..geomadr + geomnum {
        if m.geoms[g].ty == GeomType::Sdf {
            sdf_flex(m, d, g, fi);
        }
    }
    // Down the body's and the flex's hierarchies together (`mj_collideTree`),
    // each geom leaf against each element leaf it reaches.
    let bvh1 = &m.body_bvh[b];
    let bvh2 = &f.bvh;
    if !bvh1.nodeid.is_empty() && !bvh2.nodeid.is_empty() {
        let box2 = d.flex_bvh[fi].clone();
        let body_margin = (geomadr..geomadr + geomnum)
            .map(|g| m.geoms[g].margin + m.geoms[g].gap)
            .fold(0.0, f64::max);
        let mut cache: Option<([f64; 36], [f64; 12])> = None;
        let mut stack = vec![(0usize, 0usize)];
        while let Some((n1, n2)) = stack.pop() {
            let leaf1 = bvh1.child[n1] == [-1, -1];
            let leaf2 = bvh2.child[n2] == [-1, -1];
            if leaf1 && leaf2 {
                let g = bvh1.nodeid[n1] as usize;
                let e = bvh2.nodeid[n2] as usize;
                let geom = &m.geoms[g];
                let margin = assign_margin(m, geom.margin + f.exact.margin);
                let gap = geom.gap + f.exact.gap;
                if can(geom.contype, geom.conaffinity)
                    && sphere_reaches_box(d.geom_xpos[g], geom.rbound + margin + gap, &box2[n2])
                    && collide_obb(
                        &super::sdf::geom_aabb(m, g),
                        &box2[n2],
                        Some((d.geom_xpos[g], &d.geom_xmat[g])),
                        None,
                        margin + gap,
                        None,
                    )
                    && !matches!(geom.ty, GeomType::Plane | GeomType::Sdf)
                {
                    geom_elem(m, d, g, fi, e);
                }
                continue;
            }
            let margin = assign_margin(m, body_margin + f.exact.margin);
            if !collide_obb(
                &bvh1.aabb[n1],
                &box2[n2],
                Some((d.xipos[b], &d.ximat[b])),
                None,
                margin,
                Some(&mut cache),
            ) {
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
    // At most `MAXCONPAIR` of them, spread out, then sorted by (geom,
    // element or vertex), stably.
    let mut added: Vec<Contact> = d.contacts.drain(before..).collect();
    filter_flex_contacts(&mut added);
    let key = |c: &Contact| (c.geom[0], c.elem[1].or(c.vert[1]).unwrap_or(0));
    added.sort_by_key(key);
    d.contacts.extend(added);
}

/// `filterFlexContacts`: past `MAXCONPAIR`, keep the deepest contact,
/// then again and again the one farthest from those kept — swapping
/// them to the front as MuJoCo swaps them.
fn filter_flex_contacts(c: &mut Vec<Contact>) {
    let n = c.len();
    if n <= MAXCONPAIR {
        return;
    }
    let mut selected = vec![false; n];
    let mut min_dist = vec![1e10; n];
    let mut best = 0usize;
    let mut bestdist = -c[0].dist;
    for i in 1..n {
        if -c[i].dist > bestdist {
            bestdist = -c[i].dist;
            best = i;
        }
    }
    let mut nselected = 0;
    let mut best = Some(best);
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
        if nselected < MAXCONPAIR - 1 {
            c.swap(nselected, b);
            if nextbest == Some(nselected) {
                nextbest = Some(b);
            }
        }
        nselected += 1;
        best = nextbest;
    }
    c.truncate(nselected);
}

/// Two oriented boxes overlap, within `margin` (`mj_collideOBB`): each
/// `[center, half-size]` in its frame (`None`: the world's). With a
/// cache, the frames' products are worked out once per pair of trees.
fn collide_obb(
    aabb1: &[f64; 6],
    aabb2: &[f64; 6],
    frame1: Option<(V3, &M3)>,
    frame2: Option<(V3, &M3)>,
    margin: f64,
    cache: Option<&mut Option<([f64; 36], [f64; 12])>>,
) -> bool {
    let inf = |a: &[f64; 6]| [a[3] >= MAXVAL, a[4] >= MAXVAL, a[5] >= MAXVAL];
    let (inf1, inf2) = (inf(aabb1), inf(aabb2));
    if inf1.iter().all(|x| *x) || inf2.iter().all(|x| *x) {
        return true;
    }
    let aabb = [aabb1, aabb2];
    let frames = [frame1, frame2];
    let infinite = [inf1.iter().any(|x| *x), inf2.iter().any(|x| *x)];
    let mut normal = [[[0.0; 3]; 3]; 2];
    for i in 0..2 {
        for j in 0..3 {
            for k in 0..3 {
                normal[i][j][k] = match frames[i] {
                    Some((_, mat)) => mat[3 * k + j],
                    None => (j == k) as i32 as f64,
                };
            }
        }
    }
    let d3 = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cached = match cache {
        Some(c) => {
            if c.is_none() {
                let mut product = [0.0; 36];
                let mut offset = [0.0; 12];
                for i in 0..2 {
                    for j in 0..2 {
                        for k in 0..3 {
                            for l in 0..3 {
                                product[18 * i + 9 * j + 3 * k + l] =
                                    d3(normal[i][l], normal[j][k]);
                            }
                            offset[6 * i + 3 * j + k] =
                                frames[i].map_or(0.0, |(p, _)| d3(p, normal[j][k]));
                        }
                    }
                }
                *c = Some((product, offset));
            }
            *c
        }
        None => None,
    };
    let mut xcenter = [[0.0; 3]; 2];
    if cached.is_none() {
        for i in 0..2 {
            let ctr = [aabb[i][0], aabb[i][1], aabb[i][2]];
            xcenter[i] = match frames[i] {
                Some((p, mat)) => add(mat_vec(mat, ctr), p),
                None => ctr,
            };
        }
    }
    for j in 0..2 {
        if infinite[1 - j] {
            continue;
        }
        for k in 0..3 {
            let mut proj = [0.0; 2];
            let mut radius = [0.0; 2];
            for i in 0..2 {
                let a = aabb[i];
                match &cached {
                    None => {
                        proj[i] = d3(xcenter[i], normal[j][k]);
                        radius[i] = (a[3] * d3(normal[i][0], normal[j][k])).abs()
                            + (a[4] * d3(normal[i][1], normal[j][k])).abs()
                            + (a[5] * d3(normal[i][2], normal[j][k])).abs();
                    }
                    Some((product, offset)) => {
                        let adr = 18 * i + 9 * j + 3 * k;
                        proj[i] = a[0] * product[adr]
                            + a[1] * product[adr + 1]
                            + a[2] * product[adr + 2]
                            + offset[6 * i + 3 * j + k];
                        radius[i] = (a[3] * product[adr]).abs()
                            + (a[4] * product[adr + 1]).abs()
                            + (a[5] * product[adr + 2]).abs();
                    }
                }
            }
            if radius[0] + radius[1] + margin < (proj[1] - proj[0]).abs() {
                return false;
            }
        }
    }
    true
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
struct Side {
    priority: i32,
    condim: usize,
    solmix: f64,
    sol: Sol,
    friction: [f64; 3],
    adhesion: f64,
}

impl Side {
    fn geom(g: &Geom) -> Self {
        Self {
            priority: g.priority,
            condim: g.condim,
            solmix: g.solmix,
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
            solmix: ex.solmix,
            sol: Sol {
                solref: ex.solref,
                solimp: ex.solimp,
            },
            friction: ex.friction,
            adhesion: 0.0,
        }
    }
}

/// `mj_contactParam` with a flex on either side.
fn contact_param_sides(a: &Side, b: &Side) -> (usize, [f64; 5], Sol, f64) {
    let (condim, fr, sol, adhesion) = if a.priority > b.priority {
        (a.condim, a.friction, a.sol, a.adhesion)
    } else if a.priority < b.priority {
        (b.condim, b.friction, b.sol, b.adhesion)
    } else {
        let (s1, s2) = (a.solmix, b.solmix);
        let mix = if s1 >= MINVAL && s2 >= MINVAL {
            s1 / (s1 + s2)
        } else if s1 < MINVAL && s2 < MINVAL {
            0.5
        } else if s1 < MINVAL {
            0.0
        } else {
            1.0
        };
        let (r1, r2) = (a.sol.solref, b.sol.solref);
        let solref = if r1[0] > 0.0 && r2[0] > 0.0 {
            [0, 1].map(|i| mix * r1[i] + (1.0 - mix) * r2[i])
        } else {
            [0, 1].map(|i| r1[i].min(r2[i]))
        };
        let solimp = [0, 1, 2, 3, 4].map(|i| mix * a.sol.solimp[i] + (1.0 - mix) * b.sol.solimp[i]);
        (
            a.condim.max(b.condim),
            [0, 1, 2].map(|i| a.friction[i].max(b.friction[i])),
            Sol { solref, solimp },
            a.adhesion + b.adhesion,
        )
    };
    (condim, [fr[0], fr[0], fr[1], fr[2], fr[2]], sol, adhesion)
}

/// `mj_contactParam` between a geom and a flex.
fn contact_param_flex(g: &Geom, f: &super::flex::Flex) -> (usize, [f64; 5], Sol, f64) {
    contact_param_sides(&Side::geom(g), &Side::flex(f))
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
    let (condim, friction, sol, adhesion) = contact_param_flex(&m.geoms[g], &m.flexes[fi]);
    let mut frame = [0.0; 9];
    frame[..3].copy_from_slice(&pre.normal);
    frame[3..6].copy_from_slice(&pre.tangent);
    make_frame(&mut frame);
    let (solref, solimp, friction) = if m.opt.override_contacts {
        (m.opt.o_sol.solref, m.opt.o_sol.solimp, m.opt.o_friction)
    } else {
        (sol.solref, sol.solimp, friction)
    };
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
        h: [0.0; 36],
        dim: if adhesion != 0.0 && pre.dist >= margin {
            1
        } else {
            condim
        },
        geom: [g, usize::MAX],
        exclude: (pre.dist >= margin && adhesion == 0.0) as u8,
        efc_address: None,
        adhesion,
        flex: [None, Some(fi)],
        elem: [None, elem],
        vert: [None, vert],
    });
}

/// An SDF geom against a cloth's triangles (`mj_collideSdfFlex`).
fn sdf_flex(m: &Model, d: &mut Data, g: usize, fi: usize) {
    let f = &m.flexes[fi];
    let margin = assign_margin(m, m.geoms[g].margin + f.exact.margin);
    for (c, e) in super::sdf::flex_sdf(m, d, g, fi) {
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
        h: [0.0; 36],
        dim: if adhesion != 0.0 && pre.dist >= margin {
            1
        } else {
            condim
        },
        geom: ids.geom,
        exclude: (pre.dist >= margin && adhesion == 0.0) as u8,
        efc_address: None,
        adhesion,
        flex: ids.flex,
        elem: ids.elem,
        vert: ids.vert,
    });
}

/// Two flex elements (`mj_collideElems`): segments as capsules, anything
/// else by GJK; no margin within one flex.
fn collide_elems(m: &Model, d: &mut Data, f1: usize, e1: usize, f2: usize, e2: usize) {
    let (fa, fb) = (&m.flexes[f1], &m.flexes[f2]);
    let (mut margin, mut gap) = (
        assign_margin(m, fa.exact.margin + fb.exact.margin),
        fa.exact.gap + fb.exact.gap,
    );
    if f1 == f2 {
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
    let (x1, x2) = (&d.flexvert_xpos[f1], &d.flexvert_xpos[f2]);
    let con: Vec<Pre> = if d1 == 1 && d2 == 1 {
        let (p1, m1, s1) = edge_capsule(x1, v1, fa.radius);
        let (p2, m2, s2) = edge_capsule(x2, v2, fb.radius);
        capsule_capsule(margin + gap, p1, &m1, s1, p2, &m2, s2)
    } else {
        let pts1: Vec<V3> = v1.iter().map(|&v| x1[v]).collect();
        let pts2: Vec<V3> = v2.iter().map(|&v| x2[v]).collect();
        let c1 = [
            d.flexelem_aabb[f1][e1][0],
            d.flexelem_aabb[f1][e1][1],
            d.flexelem_aabb[f1][e1][2],
        ];
        let c2 = [
            d.flexelem_aabb[f2][e2][0],
            d.flexelem_aabb[f2][e2][1],
            d.flexelem_aabb[f2][e2][2],
        ];
        let mut o1 = gjk::Obj::flex(pts1, c1, fa.radius, margin + gap);
        let mut o2 = gjk::Obj::flex(pts2, c2, fb.radius, margin + gap);
        penetrate(m, &mut o1, &mut o2, 1, margin + gap)
    };
    if con.is_empty() {
        return;
    }
    let params = contact_param_sides(&Side::flex(fa), &Side::flex(fb));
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
    let params = contact_param_sides(&Side::flex(f), &Side::flex(f));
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
    let (_, friction, sol, adhesion) = contact_param_sides(&Side::flex(f), &Side::flex(f));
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
/// longest side of its box (`mj_collideFlexSAP`), in single precision as
/// MuJoCo sorts them.
fn flex_sap(m: &Model, d: &mut Data, fi: usize) {
    let f = &m.flexes[fi];
    let elid: Vec<usize> = (0..f.elem.len() / (f.dim + 1))
        .filter(|&e| f.elem_active(e))
        .collect();
    let n = elid.len();
    if n < 2 {
        return;
    }
    let aamm: Vec<[f64; 6]> = elid
        .iter()
        .map(|&e| {
            let b = d.flexelem_aabb[fi][e];
            [
                b[0] - b[3],
                b[1] - b[4],
                b[2] - b[5],
                b[0] + b[3],
                b[1] + b[4],
                b[2] + b[5],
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
    let mut sorted: Vec<(f32, usize, bool)> = Vec::with_capacity(2 * n);
    for (i, a) in aamm.iter().enumerate() {
        sorted.push((a[axis] as f32, i, false));
        sorted.push((a[axis + 3] as f32, i, true));
    }
    // A stable sort, as MuJoCo's merge sort is.
    sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut active: Vec<usize> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let maxpair = (n * (n - 1) / 2).min(1_000_000);
    'sweep: for &(_, id, ismax) in &sorted {
        if !ismax {
            for &id1 in &active {
                let (a, b) = (&aamm[id1], &aamm[id]);
                if a[ay] > b[ay + 3] || b[ay] > a[ay + 3] || a[az] > b[az + 3] || b[az] > a[az + 3]
                {
                    continue;
                }
                pairs.push((id1, id));
                if pairs.len() >= maxpair {
                    break 'sweep;
                }
            }
            active.push(id);
        } else if let Some(j) = active.iter().position(|&a| a == id) {
            active.remove(j);
        }
    }
    for (i1, i2) in pairs {
        collide_elems(m, d, fi, elid[i1], fi, elid[i2]);
    }
}

/// Two flex hierarchies together (`mj_collideTree`'s flex : flex), a flex
/// with itself visiting each pair of nodes once.
fn flex_tree(m: &Model, d: &mut Data, f1: usize, f2: usize) {
    let (b1, b2) = (&m.flexes[f1].bvh, &m.flexes[f2].bvh);
    if b1.nodeid.is_empty() || b2.nodeid.is_empty() {
        return;
    }
    let (a1, a2) = (d.flex_bvh[f1].clone(), d.flex_bvh[f2].clone());
    let margin = assign_margin(m, m.flexes[f1].exact.margin + m.flexes[f2].exact.margin);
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
fn flex_flex(m: &Model, d: &mut Data) {
    let nf = m.flexes.len();
    let can = |a: &super::flex::Flex, b: &super::flex::Flex| {
        (a.contype & b.conaffinity) != 0 || (b.contype & a.conaffinity) != 0
    };
    for f1 in 0..nf {
        for f2 in f1 + 1..nf {
            if !can(&m.flexes[f1], &m.flexes[f2]) {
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
            filter_flex_contacts(&mut added);
            let key = |c: &Contact| {
                (
                    c.elem[0].or(c.vert[0]).unwrap_or(0),
                    c.elem[1].or(c.vert[1]).unwrap_or(0),
                )
            };
            added.sort_by_key(key);
            d.contacts.extend(added);
        }
    }
    for fi in 0..nf {
        let f = &m.flexes[fi];
        if f.rigid || (f.contype & f.conaffinity) == 0 {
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
        if mode != 1 && !f.bvh.nodeid.is_empty() {
            if mode == 2 || (mode == 4 && f.dim == 3) {
                flex_tree(m, d, fi, fi);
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
        filter_flex_contacts(&mut added);
        d.contacts.extend(added);
    }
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
    for i in 0..f.vertbody.len() {
        let v = d.flexvert_xpos[fi][i];
        let dif = sub(v, pos);
        let dist = dif[0] * nrm[0] + dif[1] * nrm[1] + dif[2] * nrm[2];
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

/// A geom against one flex element (`mj_collideGeomElem`).
fn geom_elem(m: &Model, d: &mut Data, g: usize, fi: usize, e: usize) {
    let f = &m.flexes[fi];
    let geom = &m.geoms[g];
    let margin = assign_margin(m, geom.margin + f.exact.margin);
    let gap = geom.gap + f.exact.gap;
    let dim = f.dim;
    let ev = &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)];
    // Not against an element with a vertex on the geom's own body.
    // (An interpolated flex's vertices have no body.)
    if f.order == 0 && ev.iter().any(|&v| f.vertbody[v] == geom.body) {
        return;
    }
    let x = &d.flexvert_xpos[fi];
    let (pos, mat, size) = (d.geom_xpos[g], d.geom_xmat[g], geom.size);
    let mg = margin + gap;
    let rt = f.radius;
    let con: Vec<Pre> = match (dim, geom.ty) {
        (1, GeomType::Sphere | GeomType::Capsule | GeomType::Box) => {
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
        (2, GeomType::Box) => box_triangle(mg, pos, &mat, size, x[ev[0]], x[ev[1]], x[ev[2]], rt),
        (2, GeomType::Capsule) => {
            capsule_triangle(mg, pos, &mat, size, x[ev[0]], x[ev[1]], x[ev[2]], rt)
        }
        (_, GeomType::HField) => {
            let pts: Vec<V3> = ev.iter().map(|&v| x[v]).collect();
            hfield_elem(m, d, g, &pts, rt, mg)
        }
        // Any other geom: GJK against the element (`mjc_ConvexElem`).
        _ => {
            let pts: Vec<V3> = ev.iter().map(|&v| x[v]).collect();
            let mut o1 = ccd_obj(m, d, g, mg);
            let mut o2 = gjk::Obj::flex(pts.clone(), elem_center(&pts), rt, mg);
            let mut con = penetrate(m, &mut o1, &mut o2, 1, mg);
            if dim == 2 {
                for c in &mut con {
                    fix_normal(m, d, c, Some(g), None);
                }
            }
            con
        }
    };
    for c in con {
        push_flex_contact(m, d, g, fi, c, margin, Some(e), None);
    }
}

/// A height field against a flex element (`mjc_HFieldElem`): the element
/// in the field's frame, GJK against each prism of the cells under it.
fn hfield_elem(m: &Model, d: &Data, g: usize, pts: &[V3], radius: f64, margin: f64) -> Vec<Pre> {
    let Some(hf) = &m.geoms[g].hfield else {
        return Vec::new();
    };
    let (nrow, ncol) = (hf.nrow, hf.ncol);
    let size = hf.size.map(f);
    let (hpos, hmat) = (d.geom_xpos[g], &d.geom_xmat[g]);
    let center = elem_center(pts);
    let local: Vec<V3> = pts.iter().map(|p| mat_t_vec(hmat, sub(*p, hpos))).collect();
    let lcenter = mat_t_vec(hmat, sub(center, hpos));
    let (mut lo, mut hi) = (local[0], local[0]);
    for p in &local[1..] {
        for c in 0..3 {
            lo[c] = lo[c].min(p[c]);
            hi[c] = hi[c].max(p[c]);
        }
    }
    let [xmin, ymin, zmin] = lo;
    let [xmax, ymax, zmax] = hi;
    if xmin - margin > size[0]
        || xmax + margin < -size[0]
        || ymin - margin > size[1]
        || ymax + margin < -size[1]
        || zmin - margin > size[2]
        || zmax + margin < -size[3]
    {
        return Vec::new();
    }
    let span = |x: f64, s: f64, n: usize| (x + s) / (2.0 * s) * (n - 1) as f64;
    let cmin = (span(xmin, size[0], ncol).floor() as i64).max(0) as usize;
    let cmax = (span(xmax, size[0], ncol).ceil() as i64)
        .min(ncol as i64 - 1)
        .max(0) as usize;
    let rmin = (span(ymin, size[1], nrow).floor() as i64).max(0) as usize;
    let rmax = (span(ymax, size[1], nrow).ceil() as i64)
        .min(nrow as i64 - 1)
        .max(0) as usize;
    let mut o1 = ccd_obj(m, d, g, 0.0);
    o1.size = size;
    let mut o2 = gjk::Obj::flex(local, lcenter, radius, margin);
    let dx = 2.0 * size[0] / (ncol - 1) as f64;
    let dy = 2.0 * size[1] / (nrow - 1) as f64;
    for v in o1.prism.iter_mut().take(3) {
        v[2] = -size[3];
    }
    let add_vert = |prism: &mut [V3; 6], r: usize, c: usize, i: usize| {
        prism[0] = prism[1];
        prism[1] = prism[2];
        prism[3] = prism[4];
        prism[4] = prism[5];
        let dr = 1 - i;
        let x = dx * c as f64 - size[0];
        let y = dy * (r + dr) as f64 - size[1];
        prism[2][0] = x;
        prism[2][1] = y;
        prism[5] = [
            x,
            y,
            hf.elevation[(r + dr) * ncol + c] as f64 * size[2] + margin,
        ];
    };
    let mut out = Vec::new();
    'rows: for r in rmin..rmax {
        add_vert(&mut o1.prism, r, cmin, 0);
        add_vert(&mut o1.prism, r, cmin, 1);
        for c in cmin + 1..=cmax {
            for i in 0..2 {
                add_vert(&mut o1.prism, r, c, i);
                let p = &o1.prism;
                if p[3][2] < zmin && p[4][2] < zmin && p[5][2] < zmin {
                    continue;
                }
                if let Some(c) = penetrate(m, &mut o1, &mut o2, 1, 0.0).first() {
                    out.push(Pre {
                        dist: c.dist,
                        pos: add(mat_vec(hmat, c.pos), hpos),
                        normal: mat_vec(hmat, c.normal),
                        tangent: [0.0; 3],
                    });
                    if out.len() >= MAXCONPAIR {
                        break 'rows;
                    }
                }
            }
        }
    }
    out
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
                if size[0] >= MINVAL && size[1] >= MINVAL && size[2] >= MINVAL {
                    let dst1 = pos1[0] * pos1[0] / (size[0] * size[0])
                        + pos1[1] * pos1[1] / (size[1] * size[1])
                        + pos1[2] * pos1[2] / (size[2] * size[2]);
                    processed[i] = if dst1 <= 1.0 {
                        ellipsoid_inside(&mut nrm, pos1, size)
                    } else {
                        ellipsoid_outside(&mut nrm, pos1, size)
                    };
                }
            }
            _ => {
                // Cylinder: the round wall only, well clear of the flat one.
                if pos1[2].abs() <= 0.95 * size[1] {
                    let dst1 = (size[1] - pos1[2].abs()).abs();
                    let dst2 = (size[0] - (pos1[0] * pos1[0] + pos1[1] * pos1[1]).sqrt()).abs();
                    if dst1 >= 0.25 * dst2 {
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
    let ps2 = [
        pos[0] * pos[0] * s2[0],
        pos[1] * pos[1] * s2[1],
        pos[2] * pos[2] * s2[2],
    ];
    let mut la = 0.0;
    for _ in 0..30 {
        let r = [1.0 / (s2[0] + la), 1.0 / (s2[1] + la), 1.0 / (s2[2] + la)];
        let val = ps2[0] * r[0] * r[0] + ps2[1] * r[1] * r[1] + ps2[2] * r[2] * r[2] - 1.0;
        if val < 1e-6 {
            break;
        }
        let deriv = -2.0
            * (ps2[0] * r[0] * r[0] * r[0]
                + ps2[1] * r[1] * r[1] * r[1]
                + ps2[2] * r[2] * r[2] * r[2]);
        if deriv > -MINVAL {
            break;
        }
        let delta = -val / deriv;
        if delta < 1e-6 {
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

/// `mjMAXVAL`.
const MAXVAL: f64 = 1e10;

/// `mjMAXCONPAIR`.
const MAXCONPAIR: usize = 50;

/// `mju_sign`: 0 at 0.
fn sign0(x: f64) -> f64 {
    if x < 0.0 {
        -1.0
    } else if x > 0.0 {
        1.0
    } else {
        0.0
    }
}

/// The sign of a planar triangle's area (`areaSign`).
fn area_sign(p1: [f64; 2], p2: [f64; 2], p3: [f64; 2]) -> f64 {
    sign0((p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1]))
}

/// The point of segment `u v` nearest `p`, and its distance
/// (`pointSegment`).
fn point_segment(p: [f64; 2], u: [f64; 2], v: [f64; 2]) -> ([f64; 2], f64) {
    let uv = [v[0] - u[0], v[1] - u[1]];
    let up = [p[0] - u[0], p[1] - u[1]];
    let a = (uv[0] * up[0] + uv[1] * up[1]) / (uv[0] * uv[0] + uv[1] * uv[1]).max(MINVAL);
    let res = if a <= 0.0 {
        u
    } else if a >= 1.0 {
        v
    } else {
        [u[0] + uv[0] * a, u[1] + uv[1] * a]
    };
    let dist = ((res[0] - p[0]) * (res[0] - p[0]) + (res[1] - p[1]) * (res[1] - p[1])).sqrt();
    (res, dist)
}

/// A sphere against a triangle of radius `rt` (`mjraw_SphereTriangle`).
fn sphere_triangle(margin: f64, s: V3, rs: f64, t1: V3, t2: V3, t3: V3, rt: f64) -> Option<Pre> {
    let rbound = margin + rs + rt;
    let sv = sub(s, t1);
    let a = sub(t2, t1);
    let b = sub(t3, t1);
    let mut n = cross(a, b);
    normalize(&mut n);
    let dst_s = dot(n, sv);
    if dst_s.abs() > rbound {
        return None;
    }
    let p3 = add_scl(sv, n, -dst_s);
    let mut v1 = a;
    let len_a = normalize(&mut v1);
    let mut v2 = cross(n, a);
    normalize(&mut v2);
    let o = [0.0, 0.0];
    let a2 = [len_a, 0.0];
    let b2 = [dot(v1, b), dot(v2, b)];
    let p = [dot(v1, p3), dot(v2, p3)];
    let s1 = area_sign(p, o, a2);
    let s2 = area_sign(p, a2, b2);
    let s3 = area_sign(p, b2, o);
    let xp = if s1 == s2 && s2 == s3 {
        p3
    } else {
        let c = [
            point_segment(p, o, a2),
            point_segment(p, a2, b2),
            point_segment(p, b2, o),
        ];
        let best = if c[0].1 < c[1].1 && c[0].1 < c[2].1 {
            0
        } else if c[1].1 < c[2].1 {
            1
        } else {
            2
        };
        let xb = c[best].0;
        add(scl(v1, xb[0]), scl(v2, xb[1]))
    };
    let mut nrm = sub(xp, sv);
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

/// A box against a triangle of radius `rt` (`mjraw_BoxTriangle`): each
/// triangle vertex against the box's nearest face, then each corner
/// against the triangle.
#[allow(clippy::too_many_arguments)]
fn box_triangle(
    margin: f64,
    pos: V3,
    mat: &M3,
    size: V3,
    t1: V3,
    t2: V3,
    t3: V3,
    rt: f64,
) -> Vec<Pre> {
    let mut out = Vec::new();
    for v in [t1, t2, t3] {
        let local = mat_t_vec(mat, sub(v, pos));
        let mut maxaxis = 0;
        let mut maxval = local[0].abs() - size[0];
        for j in 1..3 {
            let val = local[j].abs() - size[j];
            if val > maxval {
                maxval = val;
                maxaxis = j;
            }
        }
        if maxval - rt > margin {
            continue;
        }
        if (0..3).any(|j| local[j].abs() > size[j] + margin + rt) {
            continue;
        }
        if out.len() < MAXCONPAIR {
            let mut nl = [0.0; 3];
            nl[maxaxis] = if local[maxaxis] > 0.0 { 1.0 } else { -1.0 };
            let normal = mat_vec(mat, nl);
            let dist = maxval - rt;
            let offset = rt + dist * 0.5;
            out.push(Pre {
                dist,
                pos: add_scl(v, normal, -offset),
                normal,
                tangent: [0.0; 3],
            });
        }
    }
    for i in 0..8 {
        if out.len() >= MAXCONPAIR {
            break;
        }
        let vec = [
            if i & 1 != 0 { size[0] } else { -size[0] },
            if i & 2 != 0 { size[1] } else { -size[1] },
            if i & 4 != 0 { size[2] } else { -size[2] },
        ];
        let corner = add(mat_vec(mat, vec), pos);
        if let Some(c) = sphere_triangle(margin, corner, 0.0, t1, t2, t3, rt) {
            out.push(c);
        }
    }
    out
}

/// A capsule against a triangle of radius `rt` (`mjraw_CapsuleTriangle`):
/// its end spheres against the triangle, then the triangle's vertices
/// against its axis.
#[allow(clippy::too_many_arguments)]
fn capsule_triangle(
    margin: f64,
    pos: V3,
    mat: &M3,
    size: V3,
    t1: V3,
    t2: V3,
    t3: V3,
    rt: f64,
) -> Vec<Pre> {
    let (radius, len) = (size[0], size[1]);
    let axis = col(mat, 2);
    let p1 = add_scl(pos, axis, -len);
    let p2 = add_scl(pos, axis, len);
    let mut out = Vec::new();
    for p in [p1, p2] {
        out.extend(sphere_triangle(margin, p, radius, t1, t2, t3, rt));
        if out.len() >= MAXCONPAIR {
            return out;
        }
    }
    for v in [t1, t2, t3] {
        let ab = sub(p2, p1);
        let t = dot(sub(v, p1), ab) / (4.0 * len * len);
        if t <= MINVAL || t >= 1.0 - MINVAL {
            continue;
        }
        let closest = add_scl(p1, ab, t);
        let mut vec = sub(v, closest);
        let dist = normalize(&mut vec);
        if dist > radius + rt + margin {
            continue;
        }
        let mut cp = add(closest, v);
        cp = add_scl(cp, vec, radius - rt);
        out.push(Pre {
            dist: dist - radius - rt,
            pos: scl(cp, 0.5),
            normal: vec,
            tangent: [0.0; 3],
        });
        if out.len() >= MAXCONPAIR {
            return out;
        }
    }
    out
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
fn sphere_filter(m: &Model, d: &Data, g1: usize, g2: usize, margin: f64) -> bool {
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

fn narrow(m: &Model, d: &mut Data, mut g1: usize, mut g2: usize, ipair: Option<usize>) {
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
    let found = collide_pair(m, d, g1, g2, margin + gap);
    if found.is_empty() {
        return;
    }
    let (condim, friction, sol, adhesion) = match ipair {
        Some(ip) => {
            let p = &m.pairs[ip];
            (p.condim, p.friction, p.sol, p.adhesion)
        }
        None => contact_param(a, b),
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
            h: [0.0; 36],
            // Adhesive contacts stay in across the gap, normal-only there.
            dim: if adhesion != 0.0 && pre.dist >= margin {
                1
            } else {
                condim
            },
            geom: [g1, g2],
            exclude: (pre.dist >= margin && adhesion == 0.0) as u8,
            efc_address: None,
            adhesion,
            flex: [None; 2],
            elem: [None; 2],
            vert: [None; 2],
        });
    }
}

/// MuJoCo's `mj_contactParam`: the higher priority's parameters, or —
/// equal — condim and friction the larger, softness mixed by `solmix`,
/// adhesion summed.
fn contact_param(a: &Geom, b: &Geom) -> (usize, [f64; 5], Sol, f64) {
    let (condim, fr, sol, adhesion) = if a.priority > b.priority {
        (a.condim, a.friction, a.sol, a.adhesion)
    } else if a.priority < b.priority {
        (b.condim, b.friction, b.sol, b.adhesion)
    } else {
        let mix = if a.solmix >= MINVAL && b.solmix >= MINVAL {
            a.solmix / (a.solmix + b.solmix)
        } else if a.solmix < MINVAL && b.solmix < MINVAL {
            0.5
        } else if a.solmix < MINVAL {
            0.0
        } else {
            1.0
        };
        let solref = if a.sol.solref[0] > 0.0 && b.sol.solref[0] > 0.0 {
            [0, 1].map(|i| mix * a.sol.solref[i] + (1.0 - mix) * b.sol.solref[i])
        } else {
            [0, 1].map(|i| a.sol.solref[i].min(b.sol.solref[i]))
        };
        let solimp = [0, 1, 2, 3, 4].map(|i| mix * a.sol.solimp[i] + (1.0 - mix) * b.sol.solimp[i]);
        (
            a.condim.max(b.condim),
            [0, 1, 2].map(|i| a.friction[i].max(b.friction[i])),
            Sol { solref, solimp },
            a.adhesion + b.adhesion,
        )
    };
    (condim, [fr[0], fr[0], fr[1], fr[2], fr[2]], sol, adhesion)
}

/// MuJoCo's collision table.
fn collide_pair(m: &Model, d: &Data, g1: usize, g2: usize, margin: f64) -> Vec<Pre> {
    use GeomType::*;
    let (p1, m1, s1) = (d.geom_xpos[g1], &d.geom_xmat[g1], m.geoms[g1].size);
    let (p2, m2, s2) = (d.geom_xpos[g2], &d.geom_xmat[g2], m.geoms[g2].size);
    match (m.geoms[g1].ty, m.geoms[g2].ty) {
        (Plane, Plane) | (Plane, HField) | (HField, HField) | (HField, Sdf) => Vec::new(),
        (HField, _) => convex_hfield(m, d, margin, g1, g2),
        (Mesh, Sdf) => from_sdf(super::sdf::mesh_sdf(m, d, g1, g2)),
        (Sphere | Capsule | Ellipsoid | Cylinder | Box | Sdf, Sdf) => {
            from_sdf(super::sdf::sdf_sdf(m, d, g1, g2))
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
    let mut vec = sub(scl(axis, prjaxis), normal);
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

fn sphere_sphere(margin: f64, p1: V3, m1: &M3, r1: f64, p2: V3, m2: &M3, r2: f64) -> Option<Pre> {
    let dif = sub(p1, p2);
    let cdist_sqr = dot(dif, dif);
    let min_dist = margin + r1 + r2;
    if cdist_sqr > min_dist * min_dist {
        return None;
    }
    let dist = cdist_sqr.sqrt() - r1 - r2;
    let mut normal = sub(p2, p1);
    let len = norm(normal);
    if len < MINVAL {
        normal = cross(col(m1, 2), col(m2, 2));
        normalize(&mut normal);
    } else {
        normal = scl(normal, 1.0 / len);
    }
    Some(Pre {
        dist,
        pos: add(p1, scl(normal, r1 + dist / 2.0)),
        normal,
        tangent: [0.0; 3],
    })
}

fn sphere_capsule(margin: f64, p1: V3, m1: &M3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Option<Pre> {
    let axis = col(m2, 2);
    let x = dot(axis, sub(p1, p2)).clamp(-s2[1], s2[1]);
    sphere_sphere(margin, p1, m1, s1[0], add_scl(p2, axis, x), m2, s2[0])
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

fn capsule_capsule(margin: f64, p1: V3, m1: &M3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Vec<Pre> {
    let a1 = scl(col(m1, 2), s1[1]);
    let a2 = scl(col(m2, 2), s2[1]);
    let dif = sub(p1, p2);
    let ma = dot(a1, a1);
    let mb = -dot(a1, a2);
    let mc = dot(a2, a2);
    let u = -dot(a1, dif);
    let v = dot(a2, dif);
    let det = ma * mc - mb * mb;
    let ss = |c1: V3, c2: V3| sphere_sphere(margin, c1, m1, s1[0], c2, m2, s2[0]);
    if det.abs() >= MINVAL {
        let mut x1 = (mc * u - mb * v) / det;
        let mut x2 = (ma * v - mb * u) / det;
        if x1 > 1.0 {
            x1 = 1.0;
            x2 = (v - mb) / mc;
        } else if x1 < -1.0 {
            x1 = -1.0;
            x2 = (v + mb) / mc;
        }
        if x2 > 1.0 {
            x2 = 1.0;
            x1 = ((u - mb) / ma).clamp(-1.0, 1.0);
        } else if x2 < -1.0 {
            x2 = -1.0;
            x1 = ((u + mb) / ma).clamp(-1.0, 1.0);
        }
        return ss(add_scl(p1, a1, x1), add_scl(p2, a2, x2))
            .into_iter()
            .collect();
    }
    let mut out = Vec::new();
    let x2 = ((v - mb) / mc).clamp(-1.0, 1.0);
    out.extend(ss(add(p1, a1), add_scl(p2, a2, x2)));
    let x2 = ((v + mb) / mc).clamp(-1.0, 1.0);
    out.extend(ss(sub(p1, a1), add_scl(p2, a2, x2)));
    if out.len() >= 2 {
        return out;
    }
    let x1 = ((u - mb) / ma).clamp(-1.0, 1.0);
    out.extend(ss(add_scl(p1, a1, x1), add(p2, a2)));
    if out.len() >= 2 {
        return out;
    }
    let x1 = ((u + mb) / ma).clamp(-1.0, 1.0);
    out.extend(ss(add_scl(p1, a1, x1), sub(p2, a2)));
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

#[allow(clippy::too_many_lines)]
fn capsule_box(margin: f64, p1: V3, m1: &M3, s1: V3, p2: V3, m2: &M3, s2: V3) -> Vec<Pre> {
    let halflength = s1[1];
    let mut secondpos = -4.0;
    let pos = mat_t_vec(m2, sub(p1, p2));
    let axis = mat_t_vec(m2, col(m1, 2));
    let halfaxis = scl(axis, halflength);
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
    let bestdistmax = margin + 2.0 * (s1[0] + halflength + s2[0] + s2[1] + s2[2]);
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

fn clip_half_plane(poly: &[V3], coord: usize, sign: f64, limit: f64) -> Vec<V3> {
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
fn ccd_obj<'a>(m: &'a Model, d: &Data, g: usize, margin: f64) -> Obj<'a> {
    let geom = &m.geoms[g];
    Obj::new(
        geom.ty,
        geom.size,
        d.geom_xpos[g],
        d.geom_xmat[g],
        margin,
        geom.mesh.as_deref(),
    )
}

/// `mjc_penetration` with MuJoCo's tolerance and iteration cap.
fn penetrate(m: &Model, o1: &mut Obj, o2: &mut Obj, ncon: usize, margin: f64) -> Vec<Pre> {
    gjk::penetration(
        m.opt.ccd_tolerance,
        m.opt.ccd_iterations,
        o1,
        o2,
        ncon,
        margin,
    )
    .into_iter()
    .map(|c| Pre {
        dist: c.dist,
        pos: c.pos,
        normal: c.normal,
        tangent: [0.0; 3],
    })
    .collect()
}

/// Any other convex pair (`mjc_Convex`): GJK and EPA once — clipping
/// faces for up to four contacts between boxes and meshes — and, for one
/// contact between flat-sided shapes, four more looks with both geoms
/// turned a milliradian about the contact.
fn convex(m: &Model, d: &Data, margin: f64, g1: usize, g2: usize) -> Vec<Pre> {
    let mut o1 = ccd_obj(m, d, g1, margin);
    let mut o2 = ccd_obj(m, d, g2, margin);
    let max_contacts = if o1.margin > 0.0 || o2.margin > 0.0 {
        1
    } else if o1.ty == GeomType::Box && o2.ty == GeomType::Box {
        8
    } else if matches!(o1.ty, GeomType::Box | GeomType::Mesh)
        && matches!(o2.ty, GeomType::Box | GeomType::Mesh)
    {
        if m.opt.multiccd {
            4
        } else {
            1
        }
    } else {
        1
    };
    let mut con = penetrate(m, &mut o1, &mut o2, max_contacts, margin);
    if max_contacts > 1 {
        return con;
    }
    let flat = |t: GeomType| !matches!(t, GeomType::Ellipsoid | GeomType::Sphere);
    if con.len() == 1 && m.opt.multiccd && flat(m.geoms[g1].ty) && flat(m.geoms[g2].ty) {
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
                let found = penetrate(m, &mut o1, &mut o2, 1, margin);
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
    con
}

/// MuJoCo's `mju_rotateFrame`: turn a frame by `rot` about `origin`.
fn rotate_frame(origin: V3, rot: &M3, xmat: &mut M3, xpos: &mut V3) {
    *xmat = mat_mul(rot, xmat);
    let rel = sub(origin, *xpos);
    let v = sub(mat_vec(rot, rel), rel);
    *xpos = sub(*xpos, v);
}

/// A convex geom against a height field (`mjc_ConvexHField`): the
/// geom's box in the field's frame picks the cells under it, and each
/// cell's two triangles, as prisms down to the field's base, collide with
/// it on their own.
fn convex_hfield(m: &Model, d: &Data, margin: f64, g1: usize, g2: usize) -> Vec<Pre> {
    let Some(hf) = &m.geoms[g1].hfield else {
        return Vec::new();
    };
    let (nrow, ncol) = (hf.nrow, hf.ncol);
    let size = hf.size.map(f);
    let (pos1, mat1) = (d.geom_xpos[g1], &d.geom_xmat[g1]);
    let (pos2, mat2) = (d.geom_xpos[g2], &d.geom_xmat[g2]);
    let mut local_pos = mat_t_vec(mat1, sub(pos2, pos1));
    let radius = m.geoms[g2].rbound + margin;
    if size[0] < local_pos[0] - radius
        || -size[0] > local_pos[0] + radius
        || size[1] < local_pos[1] - radius
        || -size[1] > local_pos[1] + radius
        || size[2] < local_pos[2] - radius
        || -size[3] > local_pos[2] + radius
    {
        return Vec::new();
    }
    let mut o1 = ccd_obj(m, d, g1, 0.0);
    o1.size = size;
    let mut o2 = ccd_obj(m, d, g2, 0.0);
    o2.mat = mat_t_mul(mat1, mat2);
    o2.pos = local_pos;
    let mut ext = |axis: usize, sign: f64| {
        let mut dir = [0.0; 3];
        dir[axis] = sign;
        o2.support(dir)[axis]
    };
    let xmax = ext(0, 1.0);
    let xmin = ext(0, -1.0);
    let ymax = ext(1, 1.0);
    let ymin = ext(1, -1.0);
    let zmax = ext(2, 1.0);
    let zmin = ext(2, -1.0);
    if xmin - margin > size[0]
        || xmax + margin < -size[0]
        || ymin - margin > size[1]
        || ymax + margin < -size[1]
        || zmin - margin > size[2]
        || zmax + margin < -size[3]
    {
        return Vec::new();
    }
    let span = |x: f64, s: f64, n: usize| (x + s) / (2.0 * s) * (n - 1) as f64;
    let cmin = (span(xmin, size[0], ncol).floor() as i64).max(0) as usize;
    let cmax = (span(xmax, size[0], ncol).ceil() as i64)
        .min(ncol as i64 - 1)
        .max(0) as usize;
    let rmin = (span(ymin, size[1], nrow).floor() as i64).max(0) as usize;
    let rmax = (span(ymax, size[1], nrow).ceil() as i64)
        .min(nrow as i64 - 1)
        .max(0) as usize;
    o2.margin = margin;
    let dx = 2.0 * size[0] / (ncol - 1) as f64;
    let dy = 2.0 * size[1] / (nrow - 1) as f64;
    for v in o1.prism.iter_mut().take(3) {
        v[2] = -size[3];
    }
    let add_vert = |prism: &mut [V3; 6], r: usize, c: usize, i: usize| {
        prism[0] = prism[1];
        prism[1] = prism[2];
        prism[3] = prism[4];
        prism[4] = prism[5];
        let dr = 1 - i;
        let x = dx * c as f64 - size[0];
        let y = dy * (r + dr) as f64 - size[1];
        prism[2][0] = x;
        prism[2][1] = y;
        prism[5] = [
            x,
            y,
            hf.elevation[(r + dr) * ncol + c] as f64 * size[2] + margin,
        ];
    };
    let mut out = Vec::new();
    'rows: for r in rmin..rmax {
        add_vert(&mut o1.prism, r, cmin, 0);
        add_vert(&mut o1.prism, r, cmin, 1);
        for c in cmin + 1..=cmax {
            for i in 0..2 {
                add_vert(&mut o1.prism, r, c, i);
                let p = &o1.prism;
                if p[3][2] < zmin && p[4][2] < zmin && p[5][2] < zmin {
                    continue;
                }
                if let Some(c) = penetrate(m, &mut o1, &mut o2, 1, 0.0).first() {
                    local_pos = c.pos;
                    out.push(Pre {
                        dist: c.dist,
                        pos: add(mat_vec(mat1, local_pos), pos1),
                        normal: mat_vec(mat1, c.normal),
                        tangent: [0.0; 3],
                    });
                    if out.len() >= gjk::MAXCONPAIR {
                        break 'rows;
                    }
                }
            }
        }
    }
    out
}

/// Plane against an ellipsoid or a mesh (`mjc_PlaneConvex`): the deepest
/// point, and for a mesh up to two more of its hull neighbours within the
/// margin.
fn plane_convex(m: &Model, d: &Data, margin: f64, g1: usize, g2: usize) -> Vec<Pre> {
    let (pos1, mat1) = (d.geom_xpos[g1], &d.geom_xmat[g1]);
    let (pos2, mat2) = (d.geom_xpos[g2], &d.geom_xmat[g2]);
    let normal = [mat1[2], mat1[5], mat1[8]];
    let mut obj = ccd_obj(m, d, g2, 0.0);
    let dir = [-mat1[2], -mat1[5], -mat1[8]];
    let s = obj.ccd_support(dir);
    let dist = dot(normal, sub(s, pos1));
    if dist > margin {
        return Vec::new();
    }
    let mut out = vec![Pre {
        dist,
        pos: add_scl(s, normal, -0.5 * dist),
        normal,
        tangent: [0.0; 3],
    }];
    let Some(mesh) = m.geoms[g2].mesh.as_deref() else {
        return out;
    };
    let first = out[0].pos;
    let locdir = mat_t_vec(mat2, dir);
    let threshold = dot(normal, sub(pos2, pos1)) - margin;
    let rbound = m.geoms[g2].rbound;
    let add_one = |out: &mut Vec<Pre>, v: [f32; 3]| {
        let pnt = add(mat_vec(mat2, v.map(f64::from)), pos2);
        if norm(sub(pnt, first)) < 0.3 * rbound {
            return;
        }
        let dd = dot(normal, sub(pnt, pos1));
        out.push(Pre {
            dist: dd,
            pos: add_scl(pnt, normal, -0.5 * dd),
            normal,
            tangent: [0.0; 3],
        });
    };
    let vdot =
        |v: [f32; 3]| locdir[0] * v[0] as f64 + locdir[1] * v[1] as f64 + locdir[2] * v[2] as f64;
    match &mesh.graph {
        None => {
            for (i, v) in mesh.vert.iter().enumerate() {
                if out.len() >= 3 {
                    break;
                }
                if vdot(*v) > threshold && i as i32 != obj.meshindex {
                    add_one(&mut out, *v);
                }
            }
        }
        // MuJoCo reads the last support vertex as a hull index here, even
        // when a small mesh's search left a mesh index in it.
        Some(g) if obj.meshindex >= 0 => {
            let mut i = g.vert_edgeadr[obj.meshindex as usize];
            while g.edge_localid[i] >= 0 && out.len() < 3 {
                let v = mesh.vert[g.vert_globalid[g.edge_localid[i] as usize]];
                if vdot(v) > threshold {
                    add_one(&mut out, v);
                }
                i += 1;
            }
        }
        _ => {}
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
    let found = collide_pair(m, d, g1, g2, distmax);
    let mut smallest = None;
    for c in &found {
        if c.dist < dist {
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
