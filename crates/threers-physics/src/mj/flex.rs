//! Flexes (MuJoCo's deformables): a mesh of points — `dim` 1 a chain of
//! segments, 2 triangles, 3 tetrahedra — each point a body of its own
//! (three slide joints, as `<flexcomp dof="full">` makes them) or pinned to
//! its parent. Their edges carry springs and equality constraints; the
//! elements carry MuJoCo's built-in elasticity (stretch from a per-element
//! metric tensor, `mjCFlex::ComputeStiffness`; for cloth, bending from a
//! per-edge stencil, `ComputeBending`); their points collide as spheres
//! of the flex's radius.

use super::math::*;
use super::model::*;
use super::Data;
use threers::loaders::robot::{FlexExact, RobotBody, RobotJoint, RobotJointKind, RobotModel};

/// A flex in the joint-space engine.
#[derive(Debug, Clone)]
pub struct Flex {
    pub name: String,
    pub dim: usize,
    pub radius: f64,
    pub rigid: bool,
    pub centered: bool,
    /// Each vertex's body and its offset there (zero for a vertex body).
    pub vertbody: Vec<usize>,
    pub vert: Vec<V3>,
    /// `dim + 1` vertices per element; each element's edges.
    pub elem: Vec<usize>,
    pub elemedge: Vec<usize>,
    pub edges: Vec<[usize; 2]>,
    pub edge_rigid: Vec<bool>,
    pub edge_length0: Vec<f64>,
    pub edge_invweight0: Vec<f64>,
    /// A cloth edge's two opposite vertices (`flex_edgeflap`; -1 none).
    pub flaps: Vec<[i64; 2]>,
    /// 21 metric coefficients per element (`flex_stiffness`), 17 bending
    /// coefficients per edge (`flex_bending`).
    pub stiffness: Vec<f64>,
    pub bending: Vec<f64>,
    pub edge_stiffness: f64,
    pub edge_damping: f64,
    pub damping: f64,
    /// 0 none, 1 an equality on every edge.
    pub edge_equality: u8,
    /// Cloth elasticity: 0 none, 1 bending, 2 stretch, 3 both.
    pub elastic2d: u8,
    pub exact: FlexExact,
    pub contype: u32,
    pub conaffinity: u32,
    pub condim: usize,
    pub priority: i32,
    /// The elements' hierarchy, built at the reference pose; its boxes
    /// move with the flex (`Data::flex_bvh`).
    pub bvh: super::sdf_build::Bvh,
    /// Each element's layer from the surface (solids; 0 otherwise), and the
    /// element-vertex pairs that collide inside the flex (`flex_evpair`).
    pub elemlayer: Vec<usize>,
    pub evpair: Vec<[usize; 2]>,
}

impl Flex {
    /// `mj_isElemActive`: a solid's element within its active layers.
    pub fn elem_active(&self, e: usize) -> bool {
        self.dim < 3 || (self.elemlayer[e] as i64) < self.exact.activelayers as i64
    }
}

/// Each element dimension's edges, by local vertex (`eledge`).
const ELEDGE: [&[[usize; 2]]; 3] = [
    &[[0, 1]],
    &[[1, 2], [2, 0], [0, 1]],
    &[[0, 1], [1, 2], [2, 0], [2, 3], [0, 3], [1, 3]],
];

/// How a flexcomp becomes bodies: each point's body (a robot body
/// index) and its offset in it.
pub struct Plan {
    pub flex: usize,
    pub vertbody: Vec<usize>,
    pub vert: Vec<V3>,
    pub rigid: bool,
    pub centered: bool,
    /// The vertex bodies' mass and moment of inertia (`mass / npnt`,
    /// `inertiabox`).
    pub bodymass: f64,
    pub bodyinertia: f64,
    pub first_body: usize,
    pub nbody: usize,
}

/// Insert each flexcomp's vertex bodies — `name_i`, three slide joints —
/// among its parent's children where the flexcomp stood among them, as
/// `mjCFlexcomp::Make` adds them; every body index moves accordingly.
pub fn expand(robot: &RobotModel) -> (RobotModel, Vec<Plan>) {
    let mut out = robot.clone();
    out.bodies.clear();
    let nb = robot.bodies.len();
    let mut map = vec![0usize; nb];
    let mut plans: Vec<Plan> = Vec::new();
    let mut children = vec![Vec::new(); nb];
    // The world's children have no parent set.
    for (i, b) in robot.bodies.iter().enumerate().skip(1) {
        children[b.parent.unwrap_or(0)].push(i);
    }
    let expanded = |fi: usize| {
        robot.flexes[fi]
            .exact
            .as_deref()
            .is_some_and(|ex| ex.dof == 0)
    };
    let add_flex = |fi: usize, out: &mut RobotModel, map: &[usize], plans: &mut Vec<Plan>| {
        let f = &robot.flexes[fi];
        let ex = f.exact.as_deref().unwrap();
        let npnt = ex.points.len();
        let mut pinned = vec![ex.rigid; npnt];
        if !ex.rigid {
            for &p in &f.pinned {
                if p < npnt {
                    pinned[p] = true;
                }
            }
        }
        let rigid = ex.rigid || pinned.iter().all(|&p| p);
        let centered = !rigid && !pinned.iter().any(|&p| p);
        let bodymass = ex.mass / npnt as f64;
        let bodyinertia = bodymass * (2.0 * ex.inertiabox * ex.inertiabox) / 3.0;
        let parent = map[f.body];
        let first = out.bodies.len();
        let (mut vertbody, mut vert) = (Vec::new(), Vec::new());
        for (k, p) in ex.points.iter().enumerate() {
            if rigid || pinned[k] {
                vertbody.push(parent);
                vert.push(if centered { [0.0; 3] } else { *p });
                continue;
            }
            let mut nb = RobotBody {
                name: format!("{}_{k}", f.name),
                parent: Some(parent),
                ..Default::default()
            };
            nb.pose.position = threers::math::Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32);
            nb.pose.exact = Some([p[0], p[1], p[2], 1.0, 0.0, 0.0, 0.0]);
            for a in 0..3 {
                let mut j = RobotJoint::new(format!("{}_{k}_{a}", f.name), RobotJointKind::Slide);
                j.axis = threers::math::Vector3::new(
                    (a == 0) as i32 as f32,
                    (a == 1) as i32 as f32,
                    (a == 2) as i32 as f32,
                );
                nb.joints.push(j);
            }
            vertbody.push(out.bodies.len());
            vert.push([0.0; 3]);
            out.bodies.push(nb);
        }
        plans.push(Plan {
            flex: fi,
            vertbody,
            vert,
            rigid,
            centered,
            bodymass,
            bodyinertia,
            first_body: first,
            nbody: out.bodies.len() - first,
        });
    };
    // Depth first, as the bodies are listed: each body, then its children
    // with its flexcomps' bodies at their places among them.
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    map[0] = 0;
    out.bodies.push(robot.bodies[0].clone());
    while let Some((i, slot)) = stack.pop() {
        let kids = &children[i];
        for fi in 0..robot.flexes.len() {
            let f = &robot.flexes[fi];
            if f.body == i && expanded(fi) {
                let at = f.exact.as_deref().unwrap().bodies_before.min(kids.len());
                if at == slot {
                    add_flex(fi, &mut out, &map, &mut plans);
                }
            }
        }
        if slot < kids.len() {
            stack.push((i, slot + 1));
            let c = kids[slot];
            map[c] = out.bodies.len();
            let mut body = robot.bodies[c].clone();
            body.parent = body.parent.map(|p| map[p]);
            out.bodies.push(body);
            stack.push((c, 0));
        }
    }
    debug_assert_eq!(
        out.bodies.len(),
        nb + plans.iter().map(|p| p.nbody).sum::<usize>(),
        "every body is reached from the world"
    );
    plans.sort_by_key(|p| p.flex);
    for s in &mut out.sites {
        s.body = map[s.body];
    }
    for c in &mut out.cameras {
        c.body = map[c.body];
    }
    for l in &mut out.lights {
        l.body = map[l.body];
    }
    for fl in &mut out.flexes {
        fl.body = map[fl.body];
    }
    for p in &mut out.excluded_pairs {
        *p = (map[p.0], map[p.1]);
    }
    (out, plans)
}

/// Build the flexes from their plans, once the bodies are compiled
/// (`body_of` maps the expanded model's bodies to the engine's).
pub fn compile(robot: &RobotModel, plans: &[Plan], body_of: &[usize]) -> Vec<Flex> {
    let mut out = Vec::new();
    for p in plans {
        let f = &robot.flexes[p.flex];
        let ex = f.exact.as_deref().unwrap();
        let dim = f.dim;
        let mut elem: Vec<usize> = f.elements.iter().flatten().copied().collect();
        let vertbody: Vec<usize> = p.vertbody.iter().map(|&b| body_of[b]).collect();
        let _ = &mut elem;
        out.push(Flex {
            name: f.name.clone(),
            dim,
            radius: ex.radius,
            rigid: p.rigid,
            centered: p.centered,
            vertbody,
            vert: p.vert.clone(),
            elem,
            elemedge: Vec::new(),
            edges: Vec::new(),
            edge_rigid: Vec::new(),
            edge_length0: Vec::new(),
            edge_invweight0: Vec::new(),
            flaps: Vec::new(),
            stiffness: Vec::new(),
            bending: Vec::new(),
            edge_stiffness: ex.edge_stiffness,
            edge_damping: ex.edge_damping,
            damping: ex.damping,
            edge_equality: ex.edge_equality,
            elastic2d: f.elastic2d,
            exact: ex.clone(),
            contype: f.contact.contype,
            conaffinity: f.contact.conaffinity,
            condim: f.contact.condim as usize,
            priority: f.contact.priority,
            bvh: Default::default(),
            elemlayer: Vec::new(),
            evpair: Vec::new(),
        });
    }
    out
}

/// The vertices' positions at the model's pose; the elements turned
/// outward, the edges, flaps, stiffness and bending (`mjCFlex::Compile`).
pub fn finish(m: &mut Model, d: &Data) {
    for fi in 0..m.flexes.len() {
        let pos = vert_xpos(m, d, fi);
        let weld: Vec<usize> = m.flexes[fi]
            .vertbody
            .iter()
            .map(|&b| m.bodies[b].weldid)
            .collect();
        let f = &mut m.flexes[fi];
        let dim = f.dim;
        let nelem = f.elem.len() / (dim + 1);
        // Tetrahedra with right-handed faces outward.
        if dim == 3 {
            for e in 0..nelem {
                let v = &f.elem[4 * e..4 * e + 4];
                let (v0, v1, v2, v3) = (pos[v[0]], pos[v[1]], pos[v[2]], pos[v[3]]);
                let nrm = cross(sub(v1, v0), sub(v2, v0));
                let d3 = sub(v3, v0);
                if nrm[0] * d3[0] + nrm[1] * d3[1] + nrm[2] * d3[2] > 0.0 {
                    f.elem.swap(4 * e + 1, 4 * e + 2);
                }
            }
        }
        // Edges, each once, in order of first appearance.
        let mut index = std::collections::HashMap::new();
        f.edges.clear();
        f.elemedge.clear();
        for e in 0..nelem {
            let v = &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)];
            for le in ELEDGE[dim - 1] {
                let (a, b) = (v[le[0]], v[le[1]]);
                let key = (a.min(b), a.max(b));
                let id = *index.entry(key).or_insert_with(|| {
                    f.edges.push([key.0, key.1]);
                    f.edges.len() - 1
                });
                f.elemedge.push(id);
            }
        }
        // Cloth flaps (`CreateFlapStencil`): each edge's two opposite
        // vertices.
        // The stencil keeps the edge's ends in its first triangle's order.
        f.flaps = vec![[-1, -1]; f.edges.len()];
        let mut flap_edge = f.edges.clone();
        if dim == 2 {
            let mut seen = vec![false; f.edges.len()];
            for e in 0..nelem {
                let v = &f.elem[3 * e..3 * e + 3];
                for (k, le) in ELEDGE[1].iter().enumerate() {
                    let id = f.elemedge[3 * e + k];
                    let opposite = v[(le[1] + 1) % 3] as i64;
                    if !seen[id] {
                        seen[id] = true;
                        flap_edge[id] = [v[le[0]], v[le[1]]];
                        f.flaps[id][0] = opposite;
                    } else {
                        f.flaps[id][1] = opposite;
                    }
                }
            }
        }
        f.edge_rigid = f
            .edges
            .iter()
            .map(|e| f.rigid || weld[e[0]] == weld[e[1]])
            .collect();
        // Border, layers and element-vertex pairs (`CreateShellPair`).
        let (elemlayer, evpair) = shell_pairs(&f.elem, dim, nelem);
        f.elemlayer = elemlayer;
        f.evpair = evpair;
        // The active elements' hierarchy (`mjCFlex::CreateBVH`).
        let active: Vec<usize> = (0..nelem)
            .filter(|&e| dim < 3 || (f.elemlayer[e] as i64) < f.exact.activelayers as i64)
            .collect();
        let boxes: Vec<[f64; 6]> = active
            .iter()
            .map(|&e| elem_aabb(&pos, &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)], f.radius))
            .collect();
        f.bvh = super::sdf_build::boxes_bvh(&boxes);
        for n in &mut f.bvh.nodeid {
            if *n >= 0 {
                *n = active[*n as usize] as i32;
            }
        }
        // Elasticity.
        let ex = f.exact.clone();
        f.stiffness.clear();
        f.bending.clear();
        if ex.young > 0.0 {
            f.stiffness = vec![0.0; 21 * nelem];
            for t in 0..nelem {
                let v: Vec<usize> = f.elem[(dim + 1) * t..(dim + 1) * (t + 1)].to_vec();
                if dim == 2 && f.elastic2d >= 2 && ex.thickness > 0.0 {
                    stiffness_2d(
                        &mut f.stiffness,
                        &pos,
                        &v,
                        t,
                        ex.young,
                        ex.poisson,
                        ex.thickness,
                    );
                } else if dim == 3 {
                    stiffness_3d(&mut f.stiffness, &pos, &v, t, ex.young, ex.poisson);
                }
            }
            // Cloth bending, per interior edge (`ComputeBending`).
            if dim == 2 && (f.elastic2d == 1 || f.elastic2d == 3) {
                f.bending = vec![0.0; 17 * f.edges.len()];
                let mu = ex.young / (2.0 * (1.0 + ex.poisson));
                for e in 0..f.edges.len() {
                    let v = [
                        flap_edge[e][0] as i64,
                        flap_edge[e][1] as i64,
                        f.flaps[e][0],
                        f.flaps[e][1],
                    ];
                    bending(
                        &mut f.bending[17 * e..17 * e + 17],
                        &pos,
                        v,
                        mu,
                        ex.thickness,
                    );
                }
            }
        }
    }
}

fn cot(x: &[V3], v0: usize, v1: usize, v2: usize) -> f64 {
    let e1 = sub(x[v1], x[v0]);
    let e2 = sub(x[v2], x[v0]);
    let n = cross(e1, e2);
    (e1[0] * e2[0] + e1[1] * e2[1] + e1[2] * e2[2])
        / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
}

fn area(x: &[V3], v: [usize; 3]) -> f64 {
    let n = cross(sub(x[v[1]], x[v[0]]), sub(x[v[2]], x[v[0]]));
    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0
}

/// `ComputeBending`: Wardetzky et al.'s cotangent operator with Garg et
/// al.'s curved-reference term.
fn bending(out: &mut [f64], pos: &[V3], v: [i64; 4], mu: f64, thickness: f64) {
    if v[3] == -1 {
        return;
    }
    let [v0, v1, v2, v3] = v.map(|x| x as usize);
    let a01 = cot(pos, v0, v1, v2);
    let a02 = cot(pos, v0, v3, v1);
    let a03 = cot(pos, v1, v2, v0);
    let a04 = cot(pos, v1, v0, v3);
    let c = [a03 + a04, a01 + a02, -(a01 + a03), -(a02 + a04)];
    let volume = area(pos, [v0, v1, v2]) + area(pos, [v1, v0, v3]);
    let stiffness = 3.0 * mu * thickness.powf(3.0) / (24.0 * volume);
    let (p0, p1, p2, p3) = (pos[v0], pos[v1], pos[v2], pos[v3]);
    let e0 = sub(p1, p0);
    let e1 = sub(p2, p0);
    let e2 = sub(p3, p0);
    let e3 = sub(p2, p1);
    let e4 = sub(p3, p1);
    let t0 = [
        -(a03 * e1[0] + a01 * e3[0]),
        -(a03 * e1[1] + a01 * e3[1]),
        -(a03 * e1[2] + a01 * e3[2]),
    ];
    let t1 = [
        -(a04 * e2[0] + a02 * e4[0]),
        -(a04 * e2[1] + a02 * e4[1]),
        -(a04 * e2[2] + a02 * e4[2]),
    ];
    let d3 = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let sqr = d3(e0, e0);
    let cos_theta = -d3(t0, t1) / sqr;
    for i in 0..4 {
        for j in 0..4 {
            out[4 * i + j] += c[i] * c[j] * cos_theta * stiffness;
        }
    }
    let n = cross(e0, e1);
    out[16] = d3(n, e2) * (a01 - a03) * (a04 - a02) * stiffness / (sqr * sqr.sqrt());
}

/// Flex state each step (`mj_flex`): vertex positions, edge lengths, and
/// for edges that need it, their Jacobians.
pub fn kinematics(m: &Model, d: &mut Data) {
    let nv = m.nv;
    for fi in 0..m.flexes.len() {
        d.flexvert_xpos[fi] = vert_xpos(m, d, fi);
        refit(m, d, fi);
        let f = &m.flexes[fi];
        if f.rigid {
            continue;
        }
        let skip = f.edge_equality != 1
            && f.edge_damping == 0.0
            && f.edge_stiffness == 0.0
            && f.damping == 0.0;
        for (e, ed) in f.edges.iter().enumerate() {
            let (p1, p2) = (d.flexvert_xpos[fi][ed[0]], d.flexvert_xpos[fi][ed[1]]);
            let mut vec = sub(p2, p1);
            d.flexedge_length[fi][e] = normalize(&mut vec);
            d.flexedge_j[fi][e * nv..(e + 1) * nv]
                .iter_mut()
                .for_each(|x| *x = 0.0);
            if skip {
                continue;
            }
            let (b1, b2) = (f.vertbody[ed[0]], f.vertbody[ed[1]]);
            let (j1, _) = super::smooth::jac(m, d, p1, b1);
            let (j2, _) = super::smooth::jac(m, d, p2, b2);
            let row = &mut d.flexedge_j[fi][e * nv..(e + 1) * nv];
            for c in 0..nv {
                let mut acc = 0.0;
                for r in 0..3 {
                    if vec[r] != 0.0 {
                        acc += (j2[r * nv + c] - j1[r * nv + c]) * vec[r];
                    }
                }
                row[c] = acc;
            }
        }
    }
}

/// The dofs moving either body, ascending (`mj_jacDifPair`'s chain).
pub(crate) fn chain_pair(m: &Model, b1: usize, b2: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for mut b in [b1, b2] {
        while b > 0 {
            let body = &m.bodies[b];
            out.extend(body.dofadr..body.dofadr + body.dofnum);
            b = body.parent;
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Edge velocities (`flexedge_velocity = J·qvel`).
pub fn velocity(m: &Model, d: &mut Data) {
    let nv = m.nv;
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.rigid {
            continue;
        }
        for e in 0..f.edges.len() {
            let row = &d.flexedge_j[fi][e * nv..(e + 1) * nv];
            let ed = f.edges[e];
            let cols = chain_pair(m, f.vertbody[ed[0]], f.vertbody[ed[1]]);
            let vals: Vec<f64> = cols.iter().map(|&c| row[c]).collect();
            d.flexedge_velocity[fi][e] = mj_dot_sparse(&vals, &d.qvel, &cols);
        }
    }
}

/// A force on a vertex, as generalized forces: straight onto a vertex
/// body's slides, through `mj_applyFT` for a pinned vertex.
fn apply(m: &Model, d: &Data, fi: usize, v: usize, frc: V3, out: &mut [f64]) {
    let b = m.flexes[fi].vertbody[v];
    if m.body_simple[b] != 2 {
        super::smooth::apply_ft(m, d, frc, [0.0; 3], d.flexvert_xpos[fi][v], b, out);
    } else {
        let loc = mat_t_vec(&d.xmat[b], frc);
        let (adr, num) = (m.bodies[b].dofadr, m.bodies[b].dofnum);
        for x in 0..num {
            out[adr + x] += loc[x];
        }
    }
}

/// Passive forces (`mj_springdamper`'s flex parts): bending and stretch
/// for elastic elements, then edge springs and dampers.
pub fn passive(m: &Model, d: &mut Data, spring: bool, damper: bool) {
    let h = m.opt.timestep;
    for fi in 0..m.flexes.len() {
        let f = &m.flexes[fi];
        if f.dim == 1 || f.rigid {
            continue;
        }
        // Bending (`mj_flexPassiveBend`).
        if f.dim == 2 && !f.bending.is_empty() {
            let xpos = &d.flexvert_xpos[fi];
            let b = &f.bending;
            for (e, ed) in f.edges.iter().enumerate() {
                let fl = f.flaps[e];
                if fl[1] == -1 {
                    continue;
                }
                let v = [ed[0], ed[1], fl[0] as usize, fl[1] as usize];
                let edv = [
                    sub(xpos[v[1]], xpos[v[0]]),
                    sub(xpos[v[2]], xpos[v[0]]),
                    sub(xpos[v[3]], xpos[v[0]]),
                ];
                let mut frc = [[0.0; 3]; 4];
                frc[1] = cross(edv[1], edv[2]);
                frc[2] = cross(edv[2], edv[0]);
                frc[3] = cross(edv[0], edv[1]);
                for k in 0..3 {
                    frc[0][k] = -(frc[1][k] + frc[2][k] + frc[3][k]);
                }
                let mut vel = [[0.0; 3]; 4];
                let mut free = [false; 4];
                for i in 0..4 {
                    let bid = f.vertbody[v[i]];
                    free[i] = m.bodies[bid].dofnum == 3;
                    if free[i] {
                        let a = m.bodies[bid].dofadr;
                        vel[i] = [d.qvel[a], d.qvel[a + 1], d.qvel[a + 2]];
                    }
                }
                let mut sp = [0.0; 12];
                let mut dp = [0.0; 12];
                for i in 0..4 {
                    for x in 0..3 {
                        for j in 0..4 {
                            if spring {
                                sp[3 * i + x] += b[17 * e + 4 * i + j] * xpos[v[j]][x];
                            }
                            if damper {
                                dp[3 * i + x] += b[17 * e + 4 * i + j] * vel[j][x];
                            }
                        }
                        if spring {
                            sp[3 * i + x] += b[17 * e + 16] * frc[i][x];
                        }
                    }
                }
                for i in 0..4 {
                    if !free[i] {
                        continue;
                    }
                    let bi = f.vertbody[v[i]];
                    let adr = m.bodies[bi].dofadr;
                    let sl = mat_t_vec(&d.xmat[bi], [sp[3 * i], sp[3 * i + 1], sp[3 * i + 2]]);
                    let dl = mat_t_vec(&d.xmat[bi], [dp[3 * i], dp[3 * i + 1], dp[3 * i + 2]]);
                    for x in 0..3 {
                        if spring {
                            d.qfrc_spring[adr + x] -= sl[x];
                        }
                        if damper {
                            d.qfrc_damper[adr + x] -= dl[x] * f.damping;
                        }
                    }
                }
            }
        }
        // Stretch (`mj_flexPassiveStretch`).
        if !f.stiffness.is_empty() && f.stiffness[0] != 0.0 && spring {
            const EDGES: [[[usize; 2]; 6]; 2] = [
                [[1, 2], [2, 0], [0, 1], [0, 0], [0, 0], [0, 0]],
                [[0, 1], [1, 2], [2, 0], [2, 3], [0, 3], [1, 3]],
            ];
            let dim = f.dim;
            let (nedge, nvert) = if dim == 2 { (3, 3) } else { (6, 4) };
            let edges = &EDGES[dim - 2];
            let k = &f.stiffness;
            let kd = if h > 0.0 { f.damping / h } else { 0.0 };
            let xpos = &d.flexvert_xpos[fi];
            let mut qfrc = vec![[0.0; 3]; f.vertbody.len()];
            for t in 0..f.elem.len() / (dim + 1) {
                let vert = &f.elem[(dim + 1) * t..(dim + 1) * (t + 1)];
                let mut grad = [[[0.0; 3]; 2]; 6];
                for e in 0..nedge {
                    for c in 0..3 {
                        grad[e][0][c] = xpos[vert[edges[e][0]]][c] - xpos[vert[edges[e][1]]][c];
                        grad[e][1][c] = xpos[vert[edges[e][1]]][c] - xpos[vert[edges[e][0]]][c];
                    }
                }
                let mut elong = [0.0; 6];
                for e in 0..nedge {
                    let idx = f.elemedge[t * nedge + e];
                    let def = d.flexedge_length[fi][idx];
                    let prev = def - d.flexedge_velocity[fi][idx] * h;
                    let r = f.edge_length0[idx];
                    elong[e] = def * def - r * r + (def * def - prev * prev) * kd;
                }
                let mut metric = [0.0; 36];
                let mut id = 0;
                for a in 0..nedge {
                    for b in a..nedge {
                        metric[nedge * a + b] = k[21 * t + id];
                        metric[nedge * b + a] = k[21 * t + id];
                        id += 1;
                    }
                }
                let mut force = [0.0; 12];
                for a in 0..nedge {
                    for b in 0..nedge {
                        for i in 0..2 {
                            for x in 0..3 {
                                force[3 * edges[b][i] + x] -=
                                    elong[a] * grad[b][i][x] * metric[nedge * a + b];
                            }
                        }
                    }
                }
                for i in 0..nvert {
                    for x in 0..3 {
                        qfrc[vert[i]][x] += force[3 * i + x];
                    }
                }
            }
            let mut out = std::mem::take(&mut d.qfrc_spring);
            for (v, frc) in qfrc.iter().enumerate() {
                apply(m, d, fi, v, *frc, &mut out);
            }
            d.qfrc_spring = out;
        }
    }
    // Edge springs and dampers.
    let nv = m.nv;
    for (fi, f) in m.flexes.iter().enumerate() {
        let k = if spring { f.edge_stiffness } else { 0.0 };
        let b = if damper { f.edge_damping } else { 0.0 };
        if f.rigid || (k == 0.0 && b == 0.0) {
            continue;
        }
        for e in 0..f.edges.len() {
            if f.edge_rigid[e] {
                continue;
            }
            let fs = k * (f.edge_length0[e] - d.flexedge_length[fi][e]);
            let fd = -b * d.flexedge_velocity[fi][e];
            for c in 0..nv {
                let j = d.flexedge_j[fi][e * nv + c];
                if j != 0.0 {
                    d.qfrc_spring[c] += j * fs;
                    d.qfrc_damper[c] += j * fd;
                }
            }
        }
    }
}

/// `flexedge_length0` and `flexedge_invweight0` at the model's pose
/// (`mj_setConst`).
pub fn set_const(m: &mut Model, d: &Data, minv_row: &dyn Fn(&[f64]) -> f64) {
    let nv = m.nv;
    for fi in 0..m.flexes.len() {
        let n = m.flexes[fi].edges.len();
        m.flexes[fi].edge_length0 = d.flexedge_length[fi].clone();
        let mut w = vec![0.0; n];
        for e in 0..n {
            let f = &m.flexes[fi];
            let (b1, b2) = (f.vertbody[f.edges[e][0]], f.vertbody[f.edges[e][1]]);
            w[e] = if f.edge_rigid[e] {
                0.0
            } else if m.body_simple[b1] == 2 && m.body_simple[b2] == 2 {
                (1.0 / m.bodies[b1].mass + 1.0 / m.bodies[b2].mass) / 2.0
            } else {
                minv_row(&d.flexedge_j[fi][e * nv..(e + 1) * nv])
            };
        }
        m.flexes[fi].edge_invweight0 = w;
    }
}

/// The vertices' world positions.
pub fn vert_xpos(m: &Model, d: &Data, fi: usize) -> Vec<V3> {
    let f = &m.flexes[fi];
    (0..f.vertbody.len())
        .map(|i| {
            let b = f.vertbody[i];
            let v = f.vert[i];
            if f.centered || v == [0.0; 3] {
                d.xpos[b]
            } else {
                add(mat_vec(&d.xmat[b], v), d.xpos[b])
            }
        })
        .collect()
}

/// `mjCFlex::CreateShellPair`: fragments (vertices, edges or faces) shared
/// by two elements connect them; an unshared one is on the border. A
/// solid's elements get their layer (steps from a border element); a
/// cable's or cloth's border elements pair with the far vertex of each
/// neighbour.
fn shell_pairs(elem: &[usize], dim: usize, nelem: usize) -> (Vec<usize>, Vec<[usize; 2]>) {
    let mut frag: Vec<Vec<usize>> = Vec::with_capacity(nelem * (dim + 1));
    frag.resize(nelem * (dim + 1), Vec::new());
    for e in 0..nelem {
        let n = e * (dim + 1);
        let el = &elem[n..n + dim + 1];
        let mut put = |slot: usize, vs: &[usize]| {
            let mut v = vs.to_vec();
            v.push(e);
            v.extend_from_slice(vs);
            frag[n + slot] = v;
        };
        match dim {
            1 => {
                put(0, &[el[0]]);
                put(1, &[el[1]]);
            }
            2 => {
                put(0, &[el[0], el[1]]);
                put(2, &[el[1], el[2]]);
                put(1, &[el[2], el[0]]);
            }
            _ => {
                put(0, &[el[0], el[1], el[2]]);
                put(2, &[el[0], el[2], el[3]]);
                put(1, &[el[0], el[3], el[1]]);
                put(3, &[el[1], el[3], el[2]]);
            }
        }
    }
    if dim > 1 {
        for f in &mut frag {
            f[..dim].sort_unstable();
        }
    }
    frag.sort();
    let total = nelem * (dim + 1);
    let mut border = vec![false; nelem];
    let mut connect: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut cnt = 1;
    for n in 1..total {
        if frag[n - 1][..dim] == frag[n][..dim] {
            connect.push((frag[n - 1][dim], frag[n][dim], frag[n][..dim].to_vec()));
            cnt += 1;
        } else {
            if cnt == 1 {
                border[frag[n - 1][dim]] = true;
            }
            cnt = 1;
        }
    }
    if cnt == 1 && total > 0 {
        border[frag[total - 1][dim]] = true;
    }
    let mut layer = vec![0usize; nelem];
    if dim == 3 {
        layer = (0..nelem).map(|e| if border[e] { 0 } else { nelem + 1 }).collect();
        let mut change = true;
        while change {
            change = false;
            for (e1, e2, _) in &connect {
                if layer[*e1] > layer[*e2] + 1 {
                    layer[*e1] = layer[*e2] + 1;
                    change = true;
                } else if layer[*e2] > layer[*e1] + 1 {
                    layer[*e2] = layer[*e1] + 1;
                    change = true;
                }
            }
        }
    }
    let mut evpair = Vec::new();
    if dim < 3 {
        for (e1, e2, common) in &connect {
            if !(border[*e1] || border[*e2]) {
                continue;
            }
            let pair = [*e1, *e2];
            for ei in 0..2 {
                let ed = &elem[pair[ei] * (dim + 1)..(pair[ei] + 1) * (dim + 1)];
                if let Some(&v) = ed.iter().find(|v| !common.contains(v)) {
                    evpair.push([pair[1 - ei], v]);
                }
            }
        }
    }
    (layer, evpair)
}

/// An element's box, `[center, half-size]`, grown by the radius
/// (`flexelem_aabb`).
pub fn elem_aabb(x: &[V3], v: &[usize], radius: f64) -> [f64; 6] {
    let (mut lo, mut hi) = (x[v[0]], x[v[0]]);
    for &k in &v[1..] {
        for j in 0..3 {
            lo[j] = lo[j].min(x[k][j]);
            hi[j] = hi[j].max(x[k][j]);
        }
    }
    [
        0.5 * (hi[0] + lo[0]),
        0.5 * (hi[1] + lo[1]),
        0.5 * (hi[2] + lo[2]),
        0.5 * (hi[0] - lo[0]) + radius,
        0.5 * (hi[1] - lo[1]) + radius,
        0.5 * (hi[2] - lo[2]) + radius,
    ]
}

/// The element boxes and the hierarchy's boxes refit over them, leaves up
/// (`mj_updateDynamicBVH`).
fn refit(m: &Model, d: &mut Data, fi: usize) {
    let f = &m.flexes[fi];
    let dim = f.dim;
    let x = &d.flexvert_xpos[fi];
    let boxes: Vec<[f64; 6]> = (0..f.elem.len() / (dim + 1))
        .map(|e| elem_aabb(x, &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)], f.radius))
        .collect();
    let b = &f.bvh;
    let n = b.nodeid.len();
    let mut aabb = vec![[0.0; 6]; n];
    let mut modified = vec![false; n];
    for i in 0..n {
        if b.nodeid[i] >= 0 {
            aabb[i] = boxes[b.nodeid[i] as usize];
            modified[i] = true;
        }
    }
    for i in (0..n).rev() {
        if b.nodeid[i] >= 0 {
            continue;
        }
        let [c1, c2] = b.child[i].map(|c| c as usize);
        if modified[c1] || modified[c2] {
            let (a1, a2) = (aabb[c1], aabb[c2]);
            let mut lo = [0.0; 3];
            let mut hi = [0.0; 3];
            for k in 0..3 {
                lo[k] = (a1[k] - a1[k + 3]).min(a2[k] - a2[k + 3]);
                hi[k] = (a1[k] + a1[k + 3]).max(a2[k] + a2[k + 3]);
            }
            for k in 0..3 {
                aabb[i][k] = 0.5 * (hi[k] + lo[k]);
                aabb[i][k + 3] = 0.5 * (hi[k] - lo[k]);
            }
            modified[i] = true;
        }
    }
    d.flexelem_aabb[fi] = boxes;
    d.flex_bvh[fi] = aabb;
}

fn volume_2d(x: &[V3], v: &[usize]) -> f64 {
    let mut n = cross(sub(x[v[1]], x[v[0]]), sub(x[v[2]], x[v[0]]));
    normvec(&mut n) / 2.0
}

fn volume_3d(x: &[V3], v: &[usize]) -> f64 {
    let n = cross(sub(x[v[1]], x[v[0]]), sub(x[v[2]], x[v[0]]));
    let e3 = sub(x[v[3]], x[v[0]]);
    (n[0] * e3[0] + n[1] * e3[1] + n[2] * e3[2]) / 6.0
}

/// `MetricTensor`: the element's 6×6 (or 3×3) metric in triangular form.
fn metric(out: &mut [f64], t: usize, mu: f64, la: f64, basis: &[[f64; 9]], ne: usize) {
    let mut tr_e = [0.0; 6];
    let mut tr_ee = [0.0; 36];
    for e in 0..ne {
        for i in 0..3 {
            tr_e[e] += basis[e][4 * i];
        }
    }
    for a in 0..ne {
        for b in 0..ne {
            for i in 0..3 {
                for j in 0..3 {
                    tr_ee[ne * a + b] += basis[a][3 * i + j] * basis[b][3 * j + i];
                }
            }
        }
    }
    let mut id = 0;
    for a in 0..ne {
        for b in a..ne {
            out[21 * t + id] = mu * tr_ee[ne * a + b] + la * tr_e[b] * tr_e[a];
            id += 1;
        }
    }
}

fn stiffness_2d(out: &mut [f64], x: &[V3], v: &[usize], t: usize, e: f64, nu: f64, thickness: f64) {
    const EDGE2FACE: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
    const FACE: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
    let volume = volume_2d(x, v);
    let mu = e / (2.0 * (1.0 + nu)) * volume.abs() / 4.0 * thickness;
    let la = e * nu / ((1.0 + nu) * (1.0 - 2.0 * nu)) * volume.abs() / 4.0 * thickness;
    let mut basis = [[0.0; 9]; 6];
    for (k, b) in basis.iter_mut().take(3).enumerate() {
        let fl = FACE[EDGE2FACE[k][0]];
        let fr = FACE[EDGE2FACE[k][1]];
        let el = sub(x[v[fl[0]]], x[v[fl[1]]]);
        let er = sub(x[v[fr[1]]], x[v[fr[0]]]);
        let mut n = cross(er, el);
        normvec(&mut n);
        let bl = cross(n, el);
        let br = cross(er, n);
        for i in 0..3 {
            for j in 0..3 {
                b[3 * i + j] = (bl[i] * br[j] + br[i] * bl[j]) / (8.0 * volume * volume);
            }
        }
    }
    metric(out, t, mu, la, &basis, 3);
}

fn stiffness_3d(out: &mut [f64], x: &[V3], v: &[usize], t: usize, e: f64, nu: f64) {
    const EDGE2FACE: [[usize; 2]; 6] = [[2, 3], [1, 3], [2, 1], [1, 0], [0, 2], [0, 3]];
    const FACE: [[usize; 3]; 4] = [[2, 1, 0], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    let thickness = 4.0;
    let volume = volume_3d(x, v);
    let mu = e / (2.0 * (1.0 + nu)) * volume.abs() / 4.0 * thickness;
    let la = e * nu / ((1.0 + nu) * (1.0 - 2.0 * nu)) * volume.abs() / 4.0 * thickness;
    let mut basis = [[0.0; 9]; 6];
    for (k, b) in basis.iter_mut().enumerate() {
        let fl = FACE[EDGE2FACE[k][0]];
        let fr = FACE[EDGE2FACE[k][1]];
        let nl = cross(sub(x[v[fl[1]]], x[v[fl[0]]]), sub(x[v[fl[2]]], x[v[fl[0]]]));
        let nr = cross(sub(x[v[fr[1]]], x[v[fr[0]]]), sub(x[v[fr[2]]], x[v[fr[0]]]));
        for i in 0..3 {
            for j in 0..3 {
                b[3 * i + j] = (nl[i] * nr[j] + nr[i] * nl[j]) / (36.0 * 2.0 * volume * volume);
            }
        }
    }
    metric(out, t, mu, la, &basis, 6);
}
