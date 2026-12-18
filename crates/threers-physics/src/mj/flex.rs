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
    /// The vertices in the reference box's unit coordinates and the box's
    /// half-size less the radius (`flex_vert0`, `flex_size`); for the
    /// vertex constraint each vertex's edges, inverse metric and dofs
    /// (`flex_vertedge`, `flex_vertmetric`, `flexvert_J_colind`).
    pub vert0: Vec<V3>,
    pub size: V3,
    pub vertedge: Vec<Vec<usize>>,
    pub vertmetric: Vec<[f64; 4]>,
    pub vert_cols: Vec<Vec<usize>>,
    /// Interpolated (`flex_interp`): the order (0 none), the cells, the
    /// nodes' bodies and offsets, their rest positions in the grid's own
    /// frame (`flex_node0`), the empty cells, and each cell's linear
    /// stiffness matrix (`3·npe` square).
    pub order: usize,
    pub cellnum: [usize; 3],
    pub nodebody: Vec<usize>,
    pub node: Vec<V3>,
    pub node0: Vec<V3>,
    pub cell_empty: Vec<bool>,
    pub cell_stiffness: Vec<Vec<f64>>,
    /// An interpolated shell (`flex_interp < 0`): boundary nodes only,
    /// its elements the box's face quads, with bending across their
    /// edges (`flex_bending`: count, then 10 per edge).
    pub shell: bool,
    pub shell_bending: Vec<f64>,
    /// What MuJoCo's compiler would reject the flex for, found while
    /// finishing it (reported by `Model::compile`).
    pub error: Option<String>,
    /// It came compiled (an MJB file): its elements, edges, stiffness and
    /// hierarchy are MuJoCo's own, not worked out again.
    pub compiled: bool,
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
    /// The elements' vertices, renumbered when points were dropped.
    pub elements: Vec<usize>,
    /// Per created body, its mass and inertia when not all alike (an
    /// interpolated flex's nodes).
    pub masses: Vec<(f64, f64)>,
    /// Interpolated: the order (1 trilinear, 2 quadratic), the cells, the
    /// nodes' bodies (robot indices) and offsets, the empty cells.
    pub order: usize,
    pub cellnum: [usize; 3],
    pub nodebody: Vec<usize>,
    pub node: Vec<V3>,
    pub cell_empty: Vec<bool>,
    pub shell: bool,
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
            .is_some_and(|ex| ex.dof <= 4 && ex.raw_bodies.is_empty())
    };
    let add_flex = |fi: usize, out: &mut RobotModel, map: &[usize], plans: &mut Vec<Plan>| {
        let f = &robot.flexes[fi];
        let ex = f.exact.as_deref().unwrap();
        if ex.dof >= 3 {
            plans.push(expand_interp(f, ex, out, map));
            plans.last_mut().unwrap().flex = fi;
            return;
        }
        let mut points = ex.points.clone();
        let mut elements: Vec<usize> = f.elements.iter().flatten().copied().collect();
        let npnt = points.len();
        let mut pinned = vec![ex.rigid; npnt];
        if !ex.rigid {
            for &p in &f.pinned {
                if p < npnt {
                    pinned[p] = true;
                }
            }
            // A radial flex's centre is always pinned.
            if ex.dof == 1 && npnt > 0 {
                pinned[0] = true;
            }
        }
        let rigid = ex.rigid || pinned.iter().all(|&p| p);
        let centered = !rigid && !pinned.iter().any(|&p| p);
        // A direct flexcomp drops the points no element uses.
        if ex.direct {
            let mut used = vec![false; npnt];
            for &v in &elements {
                used[v] = true;
            }
            if used.iter().any(|u| !u) {
                let mut reindex = vec![0usize; npnt];
                let mut k = 0;
                for i in 0..npnt {
                    reindex[i] = k;
                    if used[i] {
                        k += 1;
                    }
                }
                for v in &mut elements {
                    *v = reindex[*v];
                }
                points = (0..npnt).filter(|&i| used[i]).map(|i| points[i]).collect();
                pinned = (0..npnt).filter(|&i| used[i]).map(|i| pinned[i]).collect();
            }
        }
        let npnt = points.len();
        let bodymass = ex.mass / npnt as f64;
        let bodyinertia = bodymass * (2.0 * ex.inertiabox * ex.inertiabox) / 3.0;
        let parent = map[f.body];
        let first = out.bodies.len();
        let (mut vertbody, mut vert) = (Vec::new(), Vec::new());
        for (k, p) in points.iter().enumerate() {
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
            let slide = |name: String, axis: [f64; 3]| {
                let mut j = RobotJoint::new(name, RobotJointKind::Slide);
                j.axis =
                    threers::math::Vector3::new(axis[0] as f32, axis[1] as f32, axis[2] as f32);
                j.axis_exact = Some(axis);
                j
            };
            match ex.dof {
                // `radial`: one slide along the point's direction.
                1 => {
                    let mut axis = *p;
                    super::model::uu_normvec(&mut axis);
                    nb.joints.push(slide(format!("{}_{k}_0", f.name), axis));
                }
                // `2d`: slides along x and y.
                2 => {
                    for a in 0..2 {
                        let mut axis = [0.0; 3];
                        axis[a] = 1.0;
                        nb.joints.push(slide(format!("{}_{k}_{a}", f.name), axis));
                    }
                }
                _ => {
                    for a in 0..3 {
                        let mut axis = [0.0; 3];
                        axis[a] = 1.0;
                        nb.joints.push(slide(format!("{}_{k}_{a}", f.name), axis));
                    }
                }
            }
            vertbody.push(out.bodies.len());
            vert.push([0.0; 3]);
            out.bodies.push(nb);
        }
        plans.push(Plan {
            flex: fi,
            vertbody,
            vert,
            elements,
            masses: Vec::new(),
            order: 0,
            cellnum: [0; 3],
            nodebody: Vec::new(),
            node: Vec::new(),
            cell_empty: Vec::new(),
            shell: false,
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
    // Raw flexes: their vertices on the model's own bodies
    // (`mjCFlex::Compile`): rigid when one body holds them all; centered
    // when every vertex is its body's origin.
    for (fi, f) in robot.flexes.iter().enumerate() {
        let Some(ex) = f.exact.as_deref().filter(|x| !x.raw_bodies.is_empty()) else {
            continue;
        };
        let nvert = ex.points.len();
        let body = |i: usize| map[ex.raw_bodies[if ex.raw_bodies.len() == 1 { 0 } else { i }]];
        let interp = !ex.raw_nodes.is_empty();
        // Rigid: given vertices on one body, or (not interpolated) all on
        // the same body. Centered: no offsets (nodes' when interpolated).
        let one = ex.raw_bodies.len() == 1 && ex.points.iter().any(|p| *p != [0.0; 3]);
        let rigid = one || (!interp && (0..nvert).all(|i| body(i) == body(0)));
        let centered = if interp {
            ex.raw_node.iter().all(|p| *p == [0.0; 3])
        } else {
            ex.points.iter().all(|p| *p == [0.0; 3])
        };
        let order = if !interp { 0 } else if ex.dof == 3 { 1 } else { 2 };
        let nn = ex.raw_nodes.len();
        plans.push(Plan {
            flex: fi,
            vertbody: (0..nvert).map(body).collect(),
            vert: ex.points.clone(),
            elements: f.elements.iter().flatten().copied().collect(),
            masses: Vec::new(),
            order,
            cellnum: if interp { ex.cellcount.map(|c| c as usize) } else { [0; 3] },
            nodebody: ex.raw_nodes.iter().map(|&b| map[b]).collect(),
            node: if centered || ex.raw_node.len() != nn {
                vec![[0.0; 3]; nn]
            } else {
                ex.raw_node.clone()
            },
            cell_empty: Vec::new(),
            shell: interp && f.elastic2d != 0,
            rigid,
            centered,
            bodymass: 0.0,
            bodyinertia: 0.0,
            first_body: out.bodies.len(),
            nbody: 0,
        });
    }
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

/// An interpolated flexcomp (`dof="trilinear"` or `"quadratic"`, volume):
/// a grid of node bodies over the points' box (`mjCFlexcomp::Make`),
/// each three slides, their masses by node (Simpson's weights for
/// quadratic) scaled to the flex's; the vertices stay on the parent,
/// moved by the nodes through the shape functions.
fn expand_interp(
    f: &threers::loaders::robot::RobotFlex,
    ex: &threers::loaders::robot::FlexExact,
    out: &mut RobotModel,
    map: &[usize],
) -> Plan {
    let order = if ex.dof == 3 { 1 } else { 2 };
    let points = &ex.points;
    let npnt = points.len();
    let elements: Vec<usize> = f.elements.iter().flatten().copied().collect();
    let mut minmax = [1e10, 1e10, 1e10, -1e10, -1e10, -1e10];
    for p in points {
        for j in 0..3 {
            minmax[j] = f64::min(minmax[j], p[j]);
            minmax[j + 3] = f64::max(minmax[j + 3], p[j]);
        }
    }
    let cell = ex.cellcount.map(|c| c.max(1) as usize);
    let (nx, ny, nz) = (
        cell[0] * order + 1,
        cell[1] * order + 1,
        cell[2] * order + 1,
    );
    let nnode = nx * ny * nz;
    // The flexcomp's own count for its pins: one cell unless direct.
    let fc_cells = if ex.direct { cell } else { [1, 1, 1] };
    let fc_nnode =
        (fc_cells[0] * order + 1) * (fc_cells[1] * order + 1) * (fc_cells[2] * order + 1);
    let mut pinned = vec![ex.rigid; npnt.max(fc_nnode).max(nnode)];
    if !ex.rigid {
        for &p in &f.pinned {
            if p < npnt {
                pinned[p] = true;
            }
        }
    }
    let nopin = !pinned[..npnt].iter().any(|&p| p);
    let mut centered = !ex.rigid && nopin;
    // A shell (`elastic2d`) keeps only its boundary nodes: the interior
    // ones are pinned, then carried along by transfinite interpolation.
    let shell = f.elastic2d != 0;
    let mut cell_empty: Vec<bool> = Vec::new();
    if shell {
        for gi in 0..nx {
            for gj in 0..ny {
                for gk in 0..nz {
                    let boundary = gi == 0 || gi == nx - 1 || gj == 0 || gj == ny - 1 || gk == 0 || gk == nz - 1;
                    if !boundary {
                        pinned[gi * ny * nz + gj * nz + gk] = true;
                    }
                }
            }
        }
    } else {
    // Empty cells (`ComputeCellEmpty`): those no element's box reaches.
    let ncells = cell[0] * cell[1] * cell[2];
    let mut has = vec![false; ncells];
    let dim = f.dim;
    let (dx, dy, dz) = (
        minmax[3] - minmax[0],
        minmax[4] - minmax[1],
        minmax[5] - minmax[2],
    );
    let idx = |coord: f64, lo: f64, d: f64, nc: usize| -> usize {
        if d <= 0.0 {
            return 0;
        }
        let c = ((coord - lo) / d * nc as f64) as i64;
        c.clamp(0, nc as i64 - 1) as usize
    };
    for e in elements.chunks(dim + 1) {
        let (mut lo, mut hi) = ([1e30; 3], [-1e30; 3]);
        for &v in e {
            for j in 0..3 {
                lo[j] = f64::min(lo[j], points[v][j]);
                hi[j] = f64::max(hi[j], points[v][j]);
            }
        }
        for ci in idx(lo[0], minmax[0], dx, cell[0])..=idx(hi[0], minmax[0], dx, cell[0]) {
            for cj in idx(lo[1], minmax[1], dy, cell[1])..=idx(hi[1], minmax[1], dy, cell[1]) {
                for ck in idx(lo[2], minmax[2], dz, cell[2])..=idx(hi[2], minmax[2], dz, cell[2]) {
                    has[ci * cell[1] * cell[2] + cj * cell[2] + ck] = true;
                }
            }
        }
    }
    cell_empty = has.iter().map(|h| !h).collect();
    // Nodes only in empty cells are pinned (`MarkEmptyCells`).
    for gi in 0..nx {
        for gj in 0..ny {
            for gk in 0..nz {
                let range = |g: usize, c: usize| {
                    let lo = if g == 0 { 0 } else { (g - 1) / order };
                    (lo, (c - 1).min(g / order))
                };
                let (i0, i1) = range(gi, cell[0]);
                let (j0, j1) = range(gj, cell[1]);
                let (k0, k1) = range(gk, cell[2]);
                let mut all_empty = true;
                for ci in i0..=i1 {
                    for cj in j0..=j1 {
                        for ck in k0..=k1 {
                            if !cell_empty[ci * cell[1] * cell[2] + cj * cell[2] + ck] {
                                all_empty = false;
                            }
                        }
                    }
                }
                if all_empty {
                    pinned[gi * ny * nz + gj * nz + gk] = true;
                }
            }
        }
    }
    }
    if centered && pinned[..nnode].iter().any(|&p| p) {
        centered = false;
    }
    let parent = map[f.body];
    let first = out.bodies.len();
    let mass_p2 = [1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0];
    let (mut nodebody, mut node, mut masses) = (Vec::new(), Vec::new(), Vec::new());
    let mut k = 0;
    for gi in 0..nx {
        for gj in 0..ny {
            for gk in 0..nz {
                let s = gi as f64 / (cell[0] * order) as f64;
                let t = gj as f64 / (cell[1] * order) as f64;
                let u = gk as f64 / (cell[2] * order) as f64;
                let p = [
                    minmax[0] + s * (minmax[3] - minmax[0]),
                    minmax[1] + t * (minmax[4] - minmax[1]),
                    minmax[2] + u * (minmax[5] - minmax[2]),
                ];
                if pinned[k] {
                    nodebody.push(parent);
                    node.push(p);
                    k += 1;
                    continue;
                }
                let mass = if order == 1 {
                    1.0
                } else {
                    let (li, lj, lk) = (gi % order, gj % order, gk % order);
                    let nc = |g: usize, l: usize, n: usize| {
                        if g > 0 && g < n - 1 && l == 0 {
                            2.0
                        } else {
                            1.0
                        }
                    };
                    let w = |l: usize| mass_p2[l];
                    w(li) * w(lj) * w(lk) * nc(gi, li, nx) * nc(gj, lj, ny) * nc(gk, lk, nz)
                };
                let mut nb = RobotBody {
                    name: format!("{}_{gi}_{gj}_{gk}", f.name),
                    parent: Some(parent),
                    ..Default::default()
                };
                nb.pose.position =
                    threers::math::Vector3::new(p[0] as f32, p[1] as f32, p[2] as f32);
                nb.pose.exact = Some([p[0], p[1], p[2], 1.0, 0.0, 0.0, 0.0]);
                for a in 0..3 {
                    let mut axis = [0.0; 3];
                    axis[a] = 1.0;
                    let mut j = RobotJoint::new(
                        format!("{}_{gi}_{gj}_{gk}_{a}", f.name),
                        RobotJointKind::Slide,
                    );
                    j.axis =
                        threers::math::Vector3::new(axis[0] as f32, axis[1] as f32, axis[2] as f32);
                    j.axis_exact = Some(axis);
                    nb.joints.push(j);
                }
                nodebody.push(out.bodies.len());
                node.push([0.0; 3]);
                masses.push((mass, mass * (2.0 * ex.inertiabox * ex.inertiabox) / 3.0));
                out.bodies.push(nb);
                k += 1;
            }
        }
    }
    let total: f64 = masses.iter().fold(0.0, |a, m| a + m.0);
    if total > 0.0 {
        let scale = ex.mass / total;
        for m in &mut masses {
            m.0 *= scale;
            m.1 *= scale;
        }
    }
    if centered {
        node.iter_mut().for_each(|n| *n = [0.0; 3]);
    }
    Plan {
        flex: 0,
        vertbody: vec![parent; npnt],
        vert: points.clone(),
        elements,
        masses,
        order,
        cellnum: cell,
        nodebody,
        node,
        cell_empty,
        shell,
        rigid: false,
        centered,
        bodymass: 0.0,
        bodyinertia: 0.0,
        first_body: first,
        nbody: out.bodies.len() - first,
    }
}

/// Build the flexes from their plans, once the bodies are compiled
/// (`body_of` maps the expanded model's bodies to the engine's).
pub fn compile(robot: &RobotModel, plans: &[Plan], body_of: &[usize]) -> Vec<Flex> {
    let mut out = Vec::new();
    for p in plans {
        let f = &robot.flexes[p.flex];
        let ex = f.exact.as_deref().unwrap();
        let dim = f.dim;
        let mut elem: Vec<usize> = p.elements.clone();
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
            vert0: Vec::new(),
            size: [0.0; 3],
            vertedge: Vec::new(),
            vertmetric: Vec::new(),
            vert_cols: Vec::new(),
            order: p.order,
            cellnum: p.cellnum,
            nodebody: p.nodebody.iter().map(|&b| body_of[b]).collect(),
            node: p.node.clone(),
            node0: Vec::new(),
            cell_empty: p.cell_empty.clone(),
            cell_stiffness: Vec::new(),
            shell: p.shell,
            shell_bending: Vec::new(),
            error: None,
            compiled: false,
        });
    }
    out
}

/// The vertices' positions at the model's pose; the elements turned
/// outward, the edges, flaps, stiffness and bending (`mjCFlex::Compile`).
pub fn finish(m: &mut Model, d: &Data) {
    finish_shape(m, d);
    vert_metric(m);
}

/// The vertex constraint's set-up (`mj_setConst`): each vertex's edges in
/// edge order, the inverse of `Σ w·dx·dxᵀ` over them (rest edges in the
/// plane, weighted by the far vertex's mass), and the dofs any of them
/// move.
fn vert_metric(m: &mut Model) {
    for fi in 0..m.flexes.len() {
        let f = &m.flexes[fi];
        if f.dim != 2 || f.edge_equality != 2 || f.rigid {
            continue;
        }
        let nvert = f.vertbody.len();
        let mut vertedge = vec![Vec::new(); nvert];
        for (e, ed) in f.edges.iter().enumerate() {
            vertedge[ed[0]].push(e);
            vertedge[ed[1]].push(e);
        }
        let mut metric = vec![[0.0; 4]; nvert];
        let mut cols = vec![Vec::new(); nvert];
        for v in 0..nvert {
            let mut b = [0.0; 4];
            let mut on = vec![false; m.nv];
            for &e in &vertedge[v] {
                let [v1, v2] = f.edges[e];
                let dx = rest_edge(f, v1, v2);
                let w = neighbour_weight(m, f, v, v1, v2);
                for row in 0..2 {
                    for col in 0..2 {
                        b[2 * row + col] += w * dx[row] * dx[col];
                    }
                }
                for bb in [f.vertbody[v1], f.vertbody[v2]] {
                    for k in super::constraint::body_chain_pub(m, bb) {
                        on[k] = true;
                    }
                }
            }
            let det = b[0] * b[3] - b[1] * b[2];
            metric[v] = if det.abs() < MINVAL {
                [0.0; 4]
            } else {
                let inv = 1.0 / det;
                [b[3] * inv, -b[1] * inv, -b[2] * inv, b[0] * inv]
            };
            cols[v] = (0..m.nv).filter(|&k| on[k]).collect();
        }
        let f = &mut m.flexes[fi];
        f.vertedge = vertedge;
        f.vertmetric = metric;
        f.vert_cols = cols;
    }
}

/// An edge at rest, `v1 → v2`, in the reference box's size.
fn rest_edge(f: &Flex, v1: usize, v2: usize) -> V3 {
    let (a, b) = (f.vert0[v1], f.vert0[v2]);
    let mut dx = sub(b, a);
    for k in 0..3 {
        dx[k] *= 2.0 * f.size[k];
    }
    dx
}

/// The far end's body mass, at least `MINVAL`.
fn neighbour_weight(m: &Model, f: &Flex, v: usize, v1: usize, v2: usize) -> f64 {
    let nb = if v == v1 { v2 } else { v1 };
    m.bodies[f.vertbody[nb]].mass.max(MINVAL)
}

/// Each vertex's two strain invariants and their Jacobians (`mj_flex`'s
/// vertex constraint; Chen, Kry and Vouga 2019), mass-scaled.
fn vert_strain(m: &Model, d: &mut Data, fi: usize) {
    let f = &m.flexes[fi];
    let nv = m.nv;
    let x = d.flexvert_xpos[fi].clone();
    let nvert = f.vertbody.len();
    let mut length = vec![[0.0; 2]; nvert];
    let mut jac = vec![0.0; 2 * nvert * nv];
    for v in 0..nvert {
        let metric = f.vertmetric[v];
        let mut a = [0.0; 6];
        for &e in &f.vertedge[v] {
            let [v1, v2] = f.edges[e];
            let dx = rest_edge(f, v1, v2);
            let dy = sub(x[v2], x[v1]);
            let w = neighbour_weight(m, f, v, v1, v2);
            a[0] += w * dy[0] * dx[0];
            a[1] += w * dy[0] * dx[1];
            a[2] += w * dy[1] * dx[0];
            a[3] += w * dy[1] * dx[1];
            a[4] += w * dy[2] * dx[0];
            a[5] += w * dy[2] * dx[1];
        }
        let fm = mul322(&a, &metric);
        let c = [
            fm[0] * fm[0] + fm[2] * fm[2] + fm[4] * fm[4],
            fm[0] * fm[1] + fm[2] * fm[3] + fm[4] * fm[5],
            fm[1] * fm[0] + fm[3] * fm[2] + fm[5] * fm[4],
            fm[1] * fm[1] + fm[3] * fm[3] + fm[5] * fm[5],
        ];
        let mass = m.bodies[f.vertbody[v]].mass;
        let scale = if mass > MINVAL { mass.sqrt() } else { 1.0 };
        length[v] = [
            (c[0] + c[3] - 2.0) * scale,
            (c[0] * c[3] - c[1] * c[2] - 1.0) * scale,
        ];
        let fb = mul322(&fm, &metric);
        let adj = [c[3], -c[1], -c[2], c[0]];
        let fadj = mul322(&fm, &adj);
        let fadj_binv = mul322(&fadj, &metric);
        let mut j0 = vec![0.0; nv];
        let mut j1 = vec![0.0; nv];
        let mat_vec32 =
            |mm: &[f64; 6], v: V3| [0, 1, 2].map(|i| mm[2 * i] * v[0] + mm[2 * i + 1] * v[1]);
        for &e in &f.vertedge[v] {
            let [v1, v2] = f.edges[e];
            let dx = rest_edge(f, v1, v2);
            let w = neighbour_weight(m, f, v, v1, v2);
            let di1dy1 = scl(mat_vec32(&fb, dx), -2.0 * w);
            let di1dy2 = scl(di1dy1, -1.0);
            let di2dy = mat_vec32(&fadj_binv, dx);
            let di2dy1 = scl(di2dy, -2.0 * w);
            let di2dy2 = scl(di2dy1, -1.0);
            let (b1, b2) = (f.vertbody[v1], f.vertbody[v2]);
            let (jac1, _) = super::smooth::jac(m, d, x[v1], b1);
            let (jac2, _) = super::smooth::jac(m, d, x[v2], b2);
            let ch1 = super::constraint::body_chain_pub(m, b1);
            let ch2 = super::constraint::body_chain_pub(m, b2);
            // `mju_mulMatTVec` over each body's chain.
            let tmul = |jc: &[f64], dv: V3, ch: &[usize], out: &mut Vec<f64>| {
                for &k in ch {
                    let mut acc = 0.0;
                    for r in 0..3 {
                        if dv[r] != 0.0 {
                            acc += jc[r * nv + k] * dv[r];
                        }
                    }
                    out[k] += acc;
                }
            };
            tmul(&jac1, di1dy1, &ch1, &mut j0);
            tmul(&jac2, di1dy2, &ch2, &mut j0);
            tmul(&jac1, di2dy1, &ch1, &mut j1);
            tmul(&jac2, di2dy2, &ch2, &mut j1);
        }
        for &k in &f.vert_cols[v] {
            jac[(2 * v) * nv + k] = j0[k] * scale;
            jac[(2 * v + 1) * nv + k] = j1[k] * scale;
        }
    }
    d.flexvert_length[fi] = length;
    d.flexvert_j[fi] = jac;
}

/// An interpolated flex's rest data (`mjCFlex::Compile`): `R0` from the
/// first non-empty cell's edges, every node and vertex in that frame, the
/// vertices' coordinates in the nodes' box, and each cell's linear
/// stiffness (`ComputeLinearStiffness`).
/// `mjCFlex::ComputeCellEmpty`: the cells no element's box reaches; a
/// triangle surface's empty cells are those reached from the border
/// through cells without elements.
fn cell_empty_of(vpos: &[V3], elem: &[usize], dim: usize, cell: [usize; 3]) -> Vec<bool> {
    let [cx, cy, cz] = cell;
    let ncells = cx * cy * cz;
    let (mut lo, mut hi) = ([1e30; 3], [-1e30; 3]);
    for p in vpos {
        for j in 0..3 {
            lo[j] = f64::min(lo[j], p[j]);
            hi[j] = f64::max(hi[j], p[j]);
        }
    }
    let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let idx = |coord: f64, j: usize, nc: usize| -> usize {
        if d[j] <= 0.0 {
            return 0;
        }
        let c = ((coord - lo[j]) / d[j] * nc as f64) as i64;
        c.clamp(0, nc as i64 - 1) as usize
    };
    let nvpe = dim + 1;
    let mut has = vec![false; ncells];
    for e in elem.chunks(nvpe) {
        let (mut elo, mut ehi) = ([1e30; 3], [-1e30; 3]);
        for &v in e {
            for j in 0..3 {
                elo[j] = f64::min(elo[j], vpos[v][j]);
                ehi[j] = f64::max(ehi[j], vpos[v][j]);
            }
        }
        for ci in idx(elo[0], 0, cx)..=idx(ehi[0], 0, cx) {
            for cj in idx(elo[1], 1, cy)..=idx(ehi[1], 1, cy) {
                for ck in idx(elo[2], 2, cz)..=idx(ehi[2], 2, cz) {
                    has[ci * cy * cz + cj * cz + ck] = true;
                }
            }
        }
    }
    let mut empty = vec![false; ncells];
    if dim == 2 && !elem.is_empty() {
        let mut visited = vec![false; ncells];
        let mut bfs = std::collections::VecDeque::new();
        for ci in 0..cx {
            for cj in 0..cy {
                for ck in 0..cz {
                    let border = ci == 0 || ci == cx - 1 || cj == 0 || cj == cy - 1 || ck == 0 || ck == cz - 1;
                    let i = ci * cy * cz + cj * cz + ck;
                    if border && !has[i] && !visited[i] {
                        visited[i] = true;
                        empty[i] = true;
                        bfs.push_back([ci as i64, cj as i64, ck as i64]);
                    }
                }
            }
        }
        while let Some([ci, cj, ck]) = bfs.pop_front() {
            for dd in [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]] {
                let (ni, nj, nk) = (ci + dd[0], cj + dd[1], ck + dd[2]);
                if ni < 0 || ni >= cx as i64 || nj < 0 || nj >= cy as i64 || nk < 0 || nk >= cz as i64 {
                    continue;
                }
                let i = ni as usize * cy * cz + nj as usize * cz + nk as usize;
                if !visited[i] && !has[i] {
                    visited[i] = true;
                    empty[i] = true;
                    bfs.push_back([ni, nj, nk]);
                }
            }
        }
    } else {
        for c in 0..ncells {
            empty[c] = !has[c];
        }
    }
    empty
}

fn interp_rest(f: &mut Flex, nodexpos: &[V3], vertxpos: &[V3]) {
    let order = f.order;
    let [cx, cy, cz] = f.cellnum;
    let (ny, nz) = (cy * order + 1, cz * order + 1);
    let mut rc = (0, 0, 0);
    'find: for ci in 0..cx {
        for cj in 0..cy {
            for ck in 0..cz {
                if f.cell_empty.is_empty() || !f.cell_empty[ci * cy * cz + cj * cz + ck] {
                    rc = (ci, cj, ck);
                    break 'find;
                }
            }
        }
    }
    let g = |i: usize, j: usize, k: usize| i * ny * nz + j * nz + k;
    let (bi, bj, bk) = (rc.0 * order, rc.1 * order, rc.2 * order);
    let g000 = g(bi, bj, bk);
    let corners = [
        g(bi + order, bj, bk),
        g(bi, bj + order, bk),
        g(bi, bj, bk + order),
    ];
    let mut r0 = [0.0; 9];
    for (row, &gc) in corners.iter().enumerate() {
        let mut v = sub(nodexpos[gc], nodexpos[g000]);
        super::model::uu_normvec(&mut v);
        r0[3 * row..3 * row + 3].copy_from_slice(&v);
    }
    for a in 0..3 {
        for b in a..3 {
            let dot = r0[3 * a] * r0[3 * b] + r0[3 * a + 1] * r0[3 * b + 1] + r0[3 * a + 2] * r0[3 * b + 2];
            let expected = if a == b { 1.0 } else { 0.0 };
            if (dot - expected).abs() > 1e-8 {
                f.error = Some(format!("flex {:?}: flex grid rotation R0 is not orthonormal", f.name));
            }
        }
    }
    // `mjuu_mulvecmat`: each row dotted with the point.
    let local = |p: V3| {
        [
            r0[0] * p[0] + r0[1] * p[1] + r0[2] * p[2],
            r0[3] * p[0] + r0[4] * p[1] + r0[5] * p[2],
            r0[6] * p[0] + r0[7] * p[1] + r0[8] * p[2],
        ]
    };
    f.node0 = nodexpos.iter().map(|p| local(*p)).collect();
    let (mut lo, mut hi) = ([1e30; 3], [-1e30; 3]);
    for p in &f.node0 {
        for k in 0..3 {
            lo[k] = f64::min(lo[k], p[k]);
            hi[k] = f64::max(hi[k], p[k]);
        }
    }
    f.size = [0, 1, 2].map(|k| (hi[k] - lo[k]) / 2.0);
    f.vert0 = vertxpos
        .iter()
        .map(|p| {
            let q = local(*p);
            [0, 1, 2].map(|k| {
                let extent = hi[k] - lo[k];
                if extent > MINVAL {
                    (q[k] - lo[k]) / extent
                } else {
                    0.5
                }
            })
        })
        .collect();
    let ex = f.exact.clone();
    f.cell_stiffness.clear();
    // A strain equality wants the stiffness's modes (of `E = 10`,
    // `nu = 0.3`: geometry only), not the stiffness.
    let strain = f.edge_equality == 3;
    let (ky, kp) = if strain { (1e1, 0.3) } else { (ex.young, ex.poisson) };
    if f.shell {
        if ex.young > 0.0 || strain {
            let nfaces = 2 * (cy * cz + cx * cz + cx * cy);
            for fe in 0..nfaces {
                let (g, axes) = face_nodes(order, f.cellnum, fe);
                let pos: Vec<V3> = g.iter().map(|&k| f.node0[k]).collect();
                let k = linear_stiffness_2d(&pos, ky, kp, order, ex.thickness, axes[2]);
                f.cell_stiffness.push(if strain {
                    let ndof = 3 * g.len();
                    let mut out = eigen_modes(&k, ndof);
                    let ws = warp_stiffness(&pos, axes[2], ky, kp, ex.thickness);
                    if ws > 0.0 {
                        let neig = out[0] as usize;
                        let w = warp_mode(&pos, order, axes[2]);
                        let sc = ws.sqrt();
                        for j in 0..ndof {
                            out[1 + neig * ndof + j] = w[j] * sc;
                        }
                        out[0] = (neig + 1) as f64;
                    }
                    out
                } else {
                    k
                });
            }
        }
        if ex.young > 0.0 && (f.elastic2d == 1 || f.elastic2d == 3) && ex.thickness > 0.0 {
            f.shell_bending = shell_bending(&f.node0, order, f.cellnum, ex.young, ex.poisson, ex.thickness);
        }
        return;
    }
    if ex.young > 0.0 || strain {
        let npe = (order + 1).pow(3);
        for fe in 0..cx * cy * cz {
            let ndof = 3 * npe;
            if !f.cell_empty.is_empty() && f.cell_empty[fe] {
                f.cell_stiffness.push(vec![0.0; ndof * ndof]);
                continue;
            }
            let (ci, cj, ck) = (fe / (cy * cz), (fe / cz) % cy, fe % cz);
            let mut pos = Vec::with_capacity(npe);
            for li in 0..=order {
                for lj in 0..=order {
                    for lk in 0..=order {
                        pos.push(f.node0[g(ci * order + li, cj * order + lj, ck * order + lk)]);
                    }
                }
            }
            let k = linear_stiffness(&pos, ky, kp, order);
            f.cell_stiffness.push(if strain { eigen_modes(&k, 3 * npe) } else { k });
        }
    }
}

/// `mjuu_eigendecompose`: cyclic Jacobi on a symmetric matrix; the
/// eigenvalues and the eigenvectors (columns).
fn jacobi(mat: &mut [f64], n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut v = vec![0.0; n * n];
    for i in 0..n {
        v[i * n + i] = 1.0;
    }
    let tol = 1e-12;
    for _ in 0..200 {
        let mut off = 0.0;
        for i in 0..n {
            for j in i + 1..n {
                off += mat[i * n + j] * mat[i * n + j];
            }
        }
        if off < tol * tol {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = mat[p * n + q];
                if apq.abs() < tol * 1e-3 {
                    continue;
                }
                let (app, aqq) = (mat[p * n + p], mat[q * n + q]);
                let tau = (aqq - app) / (2.0 * apq);
                let t = (if tau >= 0.0 { 1.0 } else { -1.0 }) / (tau.abs() + (1.0 + tau * tau).sqrt());
                let c = 1.0 / (1.0 + t * t).sqrt();
                let sn = t * c;
                mat[p * n + p] -= t * apq;
                mat[q * n + q] += t * apq;
                mat[p * n + q] = 0.0;
                mat[q * n + p] = 0.0;
                for r in 0..n {
                    if r == p || r == q {
                        continue;
                    }
                    let (mrp, mrq) = (mat[r * n + p], mat[r * n + q]);
                    let a = c * mrp - sn * mrq;
                    let b = sn * mrp + c * mrq;
                    mat[r * n + p] = a;
                    mat[p * n + r] = a;
                    mat[r * n + q] = b;
                    mat[q * n + r] = b;
                }
                for r in 0..n {
                    let (vrp, vrq) = (v[r * n + p], v[r * n + q]);
                    v[r * n + p] = c * vrp - sn * vrq;
                    v[r * n + q] = sn * vrp + c * vrq;
                }
            }
        }
    }
    ((0..n).map(|i| mat[i * n + i]).collect(), v)
}

/// `EigendecomposeStiffness`: the stiffness's modes above `1e-8` of the
/// largest, each `sqrt(lambda)·v`, after their count (`ndof²` long).
fn eigen_modes(k: &[f64], ndof: usize) -> Vec<f64> {
    let mut mat = k.to_vec();
    let (val, vec) = jacobi(&mut mat, ndof);
    let mut max = 0.0f64;
    for v in &val {
        max = max.max(v.abs());
    }
    let threshold = max * 1e-8;
    let mut out = vec![0.0; ndof * ndof];
    let mut neig = 0;
    for i in 0..ndof {
        let lam = -val[i];
        if lam > threshold {
            let sc = lam.sqrt();
            for j in 0..ndof {
                out[1 + neig * ndof + j] = sc * vec[j * ndof + i];
            }
            neig += 1;
        }
    }
    out[0] = neig as f64;
    out
}

/// `ComputeWarpMode`: a face quad's twist `(1-2s)(1-2t)` along its
/// normal, cleared of rigid motions and made unit.
fn warp_mode(pos: &[V3], order: usize, normal: usize) -> Vec<f64> {
    let nb = order + 1;
    let npe = nb * nb;
    let ndof = 3 * npe;
    let mut w = vec![0.0; ndof];
    for b0 in 0..nb {
        for b1 in 0..nb {
            let s = b0 as f64 / (nb - 1) as f64;
            let t = b1 as f64 / (nb - 1) as f64;
            w[3 * (b0 * nb + b1) + normal] = (1.0 - 2.0 * s) * (1.0 - 2.0 * t);
        }
    }
    let mut c = [0.0; 3];
    for p in pos {
        for k in 0..3 {
            c[k] += p[k];
        }
    }
    for k in 0..3 {
        c[k] /= npe as f64;
    }
    let mut rigid = vec![0.0; 6 * ndof];
    for n in 0..npe {
        rigid[3 * n] = 1.0;
        rigid[ndof + 3 * n + 1] = 1.0;
        rigid[2 * ndof + 3 * n + 2] = 1.0;
        let (rx, ry, rz) = (pos[n][0] - c[0], pos[n][1] - c[1], pos[n][2] - c[2]);
        rigid[3 * ndof + 3 * n + 1] = -rz;
        rigid[3 * ndof + 3 * n + 2] = ry;
        rigid[4 * ndof + 3 * n] = rz;
        rigid[4 * ndof + 3 * n + 2] = -rx;
        rigid[5 * ndof + 3 * n] = -ry;
        rigid[5 * ndof + 3 * n + 1] = rx;
    }
    for i in 0..6 {
        for j in 0..i {
            let mut d = 0.0;
            for k in 0..ndof {
                d += rigid[i * ndof + k] * rigid[j * ndof + k];
            }
            for k in 0..ndof {
                rigid[i * ndof + k] -= d * rigid[j * ndof + k];
            }
        }
        let mut n2 = 0.0;
        for k in 0..ndof {
            n2 += rigid[i * ndof + k] * rigid[i * ndof + k];
        }
        if n2 > 1e-20 {
            let inv = 1.0 / n2.sqrt();
            for k in 0..ndof {
                rigid[i * ndof + k] *= inv;
            }
        }
    }
    for i in 0..6 {
        let mut d = 0.0;
        for k in 0..ndof {
            d += w[k] * rigid[i * ndof + k];
        }
        for k in 0..ndof {
            w[k] -= d * rigid[i * ndof + k];
        }
    }
    let mut n2 = 0.0;
    for k in 0..ndof {
        n2 += w[k] * w[k];
    }
    if n2 > 1e-20 {
        let inv = 1.0 / n2.sqrt();
        for x in &mut w {
            *x *= inv;
        }
    }
    w
}

/// `ComputeWarpStiffness`: plate twist stiffness `D(1-nu)·4/(d0·d1)`.
fn warp_stiffness(pos: &[V3], normal: usize, e: f64, nu: f64, thickness: f64) -> f64 {
    let (a0, a1) = ((normal + 1) % 3, (normal + 2) % 3);
    let n = pos.len();
    let d0 = (pos[n - 1][a0] - pos[0][a0]).abs();
    let d1 = (pos[n - 1][a1] - pos[0][a1]).abs();
    if d0 < 1e-30 || d1 < 1e-30 {
        return 0.0;
    }
    let d = e * thickness * thickness * thickness / (12.0 * (1.0 - nu * nu));
    d * (1.0 - nu) * 4.0 / (d0 * d1)
}

/// A volume cell's nodes (`mju_flexGatherCellState`).
pub fn cell_nodes(order: usize, cellnum: [usize; 3], c: [usize; 3]) -> Vec<usize> {
    let (ny, nz) = (cellnum[1] * order + 1, cellnum[2] * order + 1);
    let mut out = Vec::with_capacity((order + 1).pow(3));
    for li in 0..=order {
        for lj in 0..=order {
            for lk in 0..=order {
                out.push((c[0] * order + li) * ny * nz + (c[1] * order + lj) * nz + c[2] * order + lk);
            }
        }
    }
    out
}

/// A strain equality's rows (`mjEQ_FLEXSTRAIN`): the element's nodes
/// turned into its corotated frame, each stored mode's dot with their
/// displacement from rest, its Jacobian, and the element's dofs.
pub fn strain_rows(m: &Model, d: &Data, fi: usize, data: &[f64]) -> Vec<(f64, Vec<f64>, Vec<usize>)> {
    let f = &m.flexes[fi];
    let order = f.order;
    let all = node_xpos(m, d, fi);
    let (gidx, quat, fe) = if f.shell {
        let fe = data[0] as usize;
        let (g, axes) = face_nodes(order, f.cellnum, fe);
        let x: Vec<V3> = g.iter().map(|&k| all[k]).collect();
        let q = face_rotation(order, &x, axes);
        (g, q, fe)
    } else {
        let c = [data[0] as usize, data[1] as usize, data[2] as usize];
        let g = cell_nodes(order, f.cellnum, c);
        let xc: Vec<V3> = g.iter().map(|&k| all[k]).collect();
        let p = [0.5; 3];
        let mut mat = [0.0; 9];
        let mut idx = 0;
        for i in 0..=order {
            for j in 0..=order {
                for kk in 0..=order {
                    let gr = [
                        dphi(p[0], i, order) * phi(p[1], j, order) * phi(p[2], kk, order),
                        phi(p[0], i, order) * dphi(p[1], j, order) * phi(p[2], kk, order),
                        phi(p[0], i, order) * phi(p[1], j, order) * dphi(p[2], kk, order),
                    ];
                    for r in 0..3 {
                        for cc in 0..3 {
                            mat[3 * r + cc] += xc[idx][r] * gr[cc];
                        }
                    }
                    idx += 1;
                }
            }
        }
        let mut q = [1.0, 0.0, 0.0, 0.0];
        mat2rot(&mut q, &mat);
        let [_, cy, cz] = f.cellnum;
        (g, quat_neg(q), c[0] * cy * cz + c[1] * cz + c[2])
    };
    let xpos: Vec<V3> = gidx.iter().map(|&k| all[k]).collect();
    let npe = gidx.len();
    let nv = m.nv;
    let mut used = vec![false; nv];
    for &g in &gidx {
        for k in super::constraint::body_chain_pub(m, f.nodebody[g]) {
            used[k] = true;
        }
    }
    let chain: Vec<usize> = (0..nv).filter(|&k| used[k]).collect();
    let nnz = chain.len();
    let node_jac: Vec<Vec<f64>> = (0..npe)
        .map(|n| {
            let (jp, _) = super::smooth::jac(m, d, xpos[n], f.nodebody[gidx[n]]);
            let mut row = vec![0.0; 3 * nnz];
            for r in 0..3 {
                for (cc, &k) in chain.iter().enumerate() {
                    row[r * nnz + cc] = jp[r * nv + k];
                }
            }
            row
        })
        .collect();
    let Some(k) = f.cell_stiffness.get(fe) else {
        return Vec::new();
    };
    let neig = k[0] as usize;
    let ndof = 3 * npe;
    let mut displ = vec![0.0; ndof];
    for n in 0..npe {
        let xr = rot_vec_quat(xpos[n], quat);
        let r0 = f.node0[gidx[n]];
        for c in 0..3 {
            displ[3 * n + c] = xr[c] - r0[c];
        }
    }
    let qinv = quat_neg(quat);
    let mut out = Vec::new();
    for eig in 0..neig {
        let ev = &k[1 + eig * ndof..1 + (eig + 1) * ndof];
        let mut residual = 0.0;
        for j in 0..ndof {
            residual += ev[j] * displ[j];
        }
        let mut sj = vec![0.0; nnz];
        for n in 0..npe {
            let w = rot_vec_quat([ev[3 * n], ev[3 * n + 1], ev[3 * n + 2]], qinv);
            for c in 0..3 {
                if w[c] == 0.0 {
                    continue;
                }
                for kk in 0..nnz {
                    sj[kk] += w[c] * node_jac[n][c * nnz + kk];
                }
            }
        }
        let mut dense = vec![0.0; nv];
        for (kk, &col) in chain.iter().enumerate() {
            dense[col] = sj[kk];
        }
        out.push((residual, dense, chain.clone()));
    }
    out
}

/// `ComputeLinearStiffness2D`: a flat face quad's membrane stiffness
/// (plane stress, in-plane strains only) by Gauss quadrature.
fn linear_stiffness_2d(pos: &[V3], e: f64, nu: f64, order: usize, thickness: f64, normal: usize) -> Vec<f64> {
    let nb = order + 1;
    let npe = nb * nb;
    let ndof = 3 * npe;
    let mut k = vec![0.0; ndof * ndof];
    let (a0, a1) = ((normal + 1) % 3, (normal + 2) % 3);
    let (p0, dpdx) = (0.5, 0.5);
    let (points, weight): (Vec<f64>, Vec<f64>) = if nb == 2 {
        (vec![-dpdx / 3f64.sqrt() + p0, dpdx / 3f64.sqrt() + p0], vec![dpdx, dpdx])
    } else {
        (
            vec![p0, -dpdx / (3.0f64 / 5.0).sqrt() + p0, dpdx / (3.0f64 / 5.0).sqrt() + p0],
            vec![8.0 / 9.0 * dpdx, 5.0 / 9.0 * dpdx, 5.0 / 9.0 * dpdx],
        )
    };
    let d0 = pos[npe - 1][a0] - pos[0][a0];
    let d1 = pos[npe - 1][a1] - pos[0][a1];
    let det_j = d0 * d1;
    let (inv0, inv1) = (1.0 / d0, 1.0 / d1);
    let la = e * nu / (1.0 - nu * nu);
    let mu = e / (2.0 * (1.0 + nu));
    type M = [[f64; 3]; 3];
    let trace = |a: &M| a[0][0] + a[1][1] + a[2][2];
    let sym = |a: &M| {
        let mut r = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                r[i][j] = (a[i][j] + a[j][i]) / 2.0;
            }
        }
        r
    };
    let inner = |a: &M, b: &M| {
        let mut r = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        r
    };
    for ps in 0..nb {
        for pt in 0..nb {
            let (s, t) = (points[ps], points[pt]);
            let dvol = weight[ps] * weight[pt] * det_j * thickness;
            let mut grad = Vec::with_capacity(npe);
            for b0 in 0..nb {
                for b1 in 0..nb {
                    grad.push([dphi(s, b0, order) * phi(t, b1, order), phi(s, b0, order) * dphi(t, b1, order)]);
                }
            }
            let inplane = [a0, a1];
            for i in 0..npe {
                for j in 0..npe {
                    for &kk in &inplane {
                        for &l in &inplane {
                            let mut du = [[0.0; 3]; 3];
                            let mut dv = [[0.0; 3]; 3];
                            du[kk][a0] = inv0 * grad[i][0];
                            du[kk][a1] = inv1 * grad[i][1];
                            dv[l][a0] = inv0 * grad[j][0];
                            dv[l][a1] = inv1 * grad[j][1];
                            let at = ndof * (3 * i + kk) + 3 * j + l;
                            k[at] -= la * trace(&du) * trace(&dv) * dvol;
                            k[at] -= mu * trace(&inner(&sym(&du), &sym(&dv))) * dvol;
                        }
                    }
                }
            }
        }
    }
    k
}

/// `ComputeInterpBending`: each edge between face quads of the box (once,
/// from the lower-numbered face), its midpoint on both faces, its
/// stiffness `D·l/h` and its rest normal jump.
fn shell_bending(node0: &[V3], order: usize, cellnum: [usize; 3], young: f64, poisson: f64, thickness: f64) -> Vec<f64> {
    let d_bend = young * thickness * thickness * thickness / (12.0 * (1.0 - poisson * poisson));
    let [cx, cy, cz] = cellnum;
    let sizes = [cy * cz, cy * cz, cx * cz, cx * cz, cx * cy, cx * cy];
    let count1 = [cz, cz, cx, cx, cy, cy];
    let mut cumul = [0usize; 6];
    for f in 1..6 {
        cumul[f] = cumul[f - 1] + sizes[f - 1];
    }
    let count0: Vec<usize> = (0..6).map(|f| sizes[f] / count1[f]).collect();
    let cells = [cx, cy, cz];
    let neighbor = |fid: usize, q0: usize, q1: usize, dir: usize, side: i64| -> (usize, usize, [f64; 2], [f64; 2]) {
        let nax = fid / 2;
        let sign_f = fid % 2;
        let (a0, a1) = ((nax + 1) % 3, (nax + 2) % 3);
        let nc1 = count1[fid];
        let la = [
            if dir == 0 { if side > 0 { 1.0 } else { 0.0 } } else { 0.5 },
            if dir == 1 { if side > 0 { 1.0 } else { 0.0 } } else { 0.5 },
        ];
        let qnb = (if dir == 0 { q0 } else { q1 }) as i64 + side;
        let qmax = if dir == 0 { count0[fid] } else { nc1 } as i64;
        if qnb >= 0 && qnb < qmax {
            let (q0b, q1b) = if dir == 0 { (qnb as usize, q1) } else { (q0, qnb as usize) };
            let lb = [
                if dir == 0 { if side > 0 { 0.0 } else { 1.0 } } else { 0.5 },
                if dir == 1 { if side > 0 { 0.0 } else { 1.0 } } else { 0.5 },
            ];
            return (fid, q0b * nc1 + q1b, la, lb);
        }
        let ax = if dir == 0 { a0 } else { a1 };
        let fid_b = 2 * ax + if side > 0 { 1 } else { 0 };
        let nc1b = count1[fid_b];
        let q_run = if dir == 0 { q1 } else { q0 };
        let q_bound = if sign_f == 1 { cells[nax] - 1 } else { 0 };
        let (q0b, q1b, lb) = if dir == 0 {
            (q_run, q_bound, [0.5, if sign_f == 1 { 1.0 } else { 0.0 }])
        } else {
            (q_bound, q_run, [if sign_f == 1 { 1.0 } else { 0.0 }, 0.5])
        };
        (fid_b, q0b * nc1b + q1b, la, lb)
    };
    struct E {
        fa: usize,
        fb: usize,
        la: [f64; 2],
        lb: [f64; 2],
    }
    let mut edges = Vec::new();
    for f in 0..6 {
        for q0 in 0..count0[f] {
            for q1 in 0..count1[f] {
                let fa = cumul[f] + q0 * count1[f] + q1;
                for dir in 0..2 {
                    for side in [-1i64, 1] {
                        let (fidb, wb, la, lb) = neighbor(f, q0, q1, dir, side);
                        let fb = cumul[fidb] + wb;
                        if fa < fb {
                            edges.push(E { fa, fb, la, lb });
                        }
                    }
                }
            }
        }
    }
    let mut out = vec![0.0; 1 + 10 * edges.len()];
    out[0] = edges.len() as f64;
    // `mjuu_normvec`.
    let nv = |v: &mut V3| super::model::uu_normvec(v);
    for (e, ed) in edges.iter().enumerate() {
        let xa: Vec<V3> = face_nodes(order, cellnum, ed.fa).0.iter().map(|&k| node0[k]).collect();
        let xb: Vec<V3> = face_nodes(order, cellnum, ed.fb).0.iter().map(|&k| node0[k]).collect();
        let (mut na, mut t1a, mut t2a) = face_frame_uu(order, &xa, ed.la);
        let (mut nb, mut t1b, mut t2b) = face_frame_uu(order, &xb, ed.lb);
        let (lna, lnb) = (nv(&mut na), nv(&mut nb));
        if lna < 1e-12 || lnb < 1e-12 {
            continue;
        }
        let dn0 = [na[0] - nb[0], na[1] - nb[1], na[2] - nb[2]];
        let (ha, la) = if ed.la[0] == 0.5 {
            let l = nv(&mut t1a);
            (nv(&mut t2a), l)
        } else {
            let h = nv(&mut t1a);
            (h, nv(&mut t2a))
        };
        let (hb, lb) = if ed.lb[0] == 0.5 {
            let l = nv(&mut t1b);
            (nv(&mut t2b), l)
        } else {
            let h = nv(&mut t1b);
            (h, nv(&mut t2b))
        };
        let h_avg = (ha + hb) / 2.0;
        let l_avg = (la + lb) / 2.0;
        let k = d_bend * l_avg / h_avg.max(1e-12);
        let o = &mut out[1 + 10 * e..1 + 10 * (e + 1)];
        o.copy_from_slice(&[ed.fa as f64, ed.fb as f64, ed.la[0], ed.la[1], ed.lb[0], ed.lb[1], k, dn0[0], dn0[1], dn0[2]]);
    }
    out
}

/// The compiler's face tangents and normal (`mjuu_crossvec`).
fn face_frame_uu(order: usize, x: &[V3], local: [f64; 2]) -> (V3, V3, V3) {
    face_frame(order, x, local)
}

/// `ComputeLinearStiffness`: a cell's small-strain stiffness by Gauss
/// quadrature, as the compiler sums it.
fn linear_stiffness(pos: &[V3], e: f64, nu: f64, order: usize) -> Vec<f64> {
    let nb = order + 1;
    let n = nb * nb * nb;
    let ndof = 3 * n;
    let mut k = vec![0.0; ndof * ndof];
    // `quadratureGaussLegendre` on [0, 1].
    let (p0, dpdx) = (0.5, 0.5);
    let (points, weight): (Vec<f64>, Vec<f64>) = if nb == 2 {
        (
            vec![-dpdx / 3f64.sqrt() + p0, dpdx / 3f64.sqrt() + p0],
            vec![dpdx, dpdx],
        )
    } else {
        (
            vec![
                p0,
                -dpdx / (3.0f64 / 5.0).sqrt() + p0,
                dpdx / (3.0f64 / 5.0).sqrt() + p0,
            ],
            vec![8.0 / 9.0 * dpdx, 5.0 / 9.0 * dpdx, 5.0 / 9.0 * dpdx],
        )
    };
    let dx = pos[n - 1][0] - pos[0][0];
    let dy = pos[n - 1][1] - pos[0][1];
    let dz = pos[n - 1][2] - pos[0][2];
    let det_j = dx * dy * dz;
    let inv_j = [1.0 / dx, 1.0 / dy, 1.0 / dz];
    let la = e * nu / (1.0 + nu) / (1.0 - 2.0 * nu);
    let mu = e / (2.0 * (1.0 + nu));
    type M = [[f64; 3]; 3];
    let trace = |a: &M| a[0][0] + a[1][1] + a[2][2];
    let sym = |a: &M| {
        let mut r = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                r[i][j] = (a[i][j] + a[j][i]) / 2.0;
            }
        }
        r
    };
    let inner = |a: &M, b: &M| {
        let mut r = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        r
    };
    for ps in 0..nb {
        for pt in 0..nb {
            for pu in 0..nb {
                let (s, t, u) = (points[ps], points[pt], points[pu]);
                let dvol = weight[ps] * weight[pt] * weight[pu] * det_j;
                let mut grad = Vec::with_capacity(n);
                for bx in 0..nb {
                    for by in 0..nb {
                        for bz in 0..nb {
                            grad.push([
                                dphi(s, bx, order) * phi(t, by, order) * phi(u, bz, order),
                                phi(s, bx, order) * dphi(t, by, order) * phi(u, bz, order),
                                phi(s, bx, order) * phi(t, by, order) * dphi(u, bz, order),
                            ]);
                        }
                    }
                }
                for i in 0..n {
                    for j in 0..n {
                        for kk in 0..3 {
                            for l in 0..3 {
                                let mut du = [[0.0; 3]; 3];
                                let mut dv = [[0.0; 3]; 3];
                                du[kk] = [
                                    inv_j[0] * grad[i][0],
                                    inv_j[1] * grad[i][1],
                                    inv_j[2] * grad[i][2],
                                ];
                                dv[l] = [
                                    inv_j[0] * grad[j][0],
                                    inv_j[1] * grad[j][1],
                                    inv_j[2] * grad[j][2],
                                ];
                                let at = ndof * (3 * i + kk) + 3 * j + l;
                                k[at] -= la * trace(&du) * trace(&dv) * dvol;
                                k[at] -= mu * trace(&inner(&sym(&du), &sym(&dv))) * dvol;
                            }
                        }
                    }
                }
            }
        }
    }
    k
}

/// `mju_shellTrackInterior`: a shell's interior nodes placed from its
/// boundary by transfinite interpolation (faces, less edges, plus corners).
pub fn tfi_interior(x: &mut [V3], nx: usize, ny: usize, nz: usize) {
    if nx < 3 || ny < 3 || nz < 3 {
        return;
    }
    let at = |x: &[V3], i: usize, j: usize, k: usize| x[i * ny * nz + j * nz + k];
    let (mx, my, mz) = (nx - 1, ny - 1, nz - 1);
    for i in 1..nx - 1 {
        for j in 1..ny - 1 {
            for k in 1..nz - 1 {
                let s = i as f64 / mx as f64;
                let t = j as f64 / my as f64;
                let u = k as f64 / mz as f64;
                let mut r = [0.0; 3];
                for d in 0..3 {
                    r[d] += (1.0 - s) * at(x, 0, j, k)[d] + s * at(x, mx, j, k)[d];
                }
                for d in 0..3 {
                    r[d] += (1.0 - t) * at(x, i, 0, k)[d] + t * at(x, i, my, k)[d];
                }
                for d in 0..3 {
                    r[d] += (1.0 - u) * at(x, i, j, 0)[d] + u * at(x, i, j, mz)[d];
                }
                for d in 0..3 {
                    r[d] -= (1.0 - t) * (1.0 - u) * at(x, i, 0, 0)[d];
                    r[d] -= (1.0 - t) * u * at(x, i, 0, mz)[d];
                    r[d] -= t * (1.0 - u) * at(x, i, my, 0)[d];
                    r[d] -= t * u * at(x, i, my, mz)[d];
                }
                for d in 0..3 {
                    r[d] -= (1.0 - s) * (1.0 - u) * at(x, 0, j, 0)[d];
                    r[d] -= (1.0 - s) * u * at(x, 0, j, mz)[d];
                    r[d] -= s * (1.0 - u) * at(x, mx, j, 0)[d];
                    r[d] -= s * u * at(x, mx, j, mz)[d];
                }
                for d in 0..3 {
                    r[d] -= (1.0 - s) * (1.0 - t) * at(x, 0, 0, k)[d];
                    r[d] -= (1.0 - s) * t * at(x, 0, my, k)[d];
                    r[d] -= s * (1.0 - t) * at(x, mx, 0, k)[d];
                    r[d] -= s * t * at(x, mx, my, k)[d];
                }
                for d in 0..3 {
                    r[d] += (1.0 - s) * (1.0 - t) * (1.0 - u) * at(x, 0, 0, 0)[d];
                    r[d] += (1.0 - s) * (1.0 - t) * u * at(x, 0, 0, mz)[d];
                    r[d] += (1.0 - s) * t * (1.0 - u) * at(x, 0, my, 0)[d];
                    r[d] += (1.0 - s) * t * u * at(x, 0, my, mz)[d];
                    r[d] += s * (1.0 - t) * (1.0 - u) * at(x, mx, 0, 0)[d];
                    r[d] += s * (1.0 - t) * u * at(x, mx, 0, mz)[d];
                    r[d] += s * t * (1.0 - u) * at(x, mx, my, 0)[d];
                    r[d] += s * t * u * at(x, mx, my, mz)[d];
                }
                x[i * ny * nz + j * nz + k] = r;
            }
        }
    }
}

/// A shell's face quad `fe` (`mju_flexGatherFaceState`): its nodes (row
/// major over the two in-plane axes) and its axes `[in-plane slow,
/// in-plane fast, normal]`.
pub fn face_nodes(order: usize, cellnum: [usize; 3], fe: usize) -> (Vec<usize>, [usize; 3]) {
    let [cx, cy, cz] = cellnum;
    let (ny, nz) = (cy * order + 1, cz * order + 1);
    let sizes = [cy * cz, cy * cz, cx * cz, cx * cz, cx * cy, cx * cy];
    let count1 = [cz, cz, cx, cx, cy, cy];
    let fixed = [0, cx * order, 0, cy * order, 0, cz * order];
    let (mut face, mut within, mut cum) = (0, fe, 0);
    for f in 0..6 {
        if fe < cum + sizes[f] {
            face = f;
            within = fe - cum;
            break;
        }
        cum += sizes[f];
    }
    let nax = face / 2;
    let (a0, a1) = ((nax + 1) % 3, (nax + 2) % 3);
    let (q0, q1) = (within / count1[face], within % count1[face]);
    let mut idx = Vec::with_capacity((order + 1) * (order + 1));
    for l0 in 0..=order {
        for l1 in 0..=order {
            let mut g = [0usize; 3];
            g[nax] = fixed[face];
            g[a0] = q0 * order + l0;
            g[a1] = q1 * order + l1;
            idx.push(g[0] * ny * nz + g[1] * nz + g[2]);
        }
    }
    (idx, [a0, a1, nax])
}

/// A face's tangents and their cross product at `local`
/// (`mju_flexFaceNormal2D`).
pub fn face_frame(order: usize, x: &[V3], local: [f64; 2]) -> (V3, V3, V3) {
    let (mut t1, mut t2) = ([0.0; 3], [0.0; 3]);
    let mut idx = 0;
    for l0 in 0..=order {
        for l1 in 0..=order {
            let g0 = dphi(local[0], l0, order) * phi(local[1], l1, order);
            let g1 = phi(local[0], l0, order) * dphi(local[1], l1, order);
            for d in 0..3 {
                t1[d] += x[idx][d] * g0;
                t2[d] += x[idx][d] * g1;
            }
            idx += 1;
        }
    }
    (cross(t1, t2), t1, t2)
}

/// A face's corotation at its centre (`mju_flexInterpRotation2D`): the
/// rotation nearest the matrix of its tangents and normal on their own
/// axes, inverted.
fn face_rotation(order: usize, x: &[V3], axes: [usize; 3]) -> Q4 {
    let (normal, t1, t2) = face_frame(order, x, [0.5, 0.5]);
    let mut vecs = [[0.0; 3]; 3];
    vecs[axes[0]] = t1;
    vecs[axes[1]] = t2;
    vecs[axes[2]] = normal;
    let mut mat = [0.0; 9];
    for col in 0..3 {
        for r in 0..3 {
            mat[3 * r + col] = vecs[col][r];
        }
    }
    let mut q = [1.0, 0.0, 0.0, 0.0];
    mat2rot(&mut q, &mat);
    quat_neg(q)
}

/// An interpolated element's corotation (`flexInterpRotation`, or the 2D
/// form for a shell's face).
pub fn element_rotation(f: &Flex, x: &[V3], fe: usize) -> Q4 {
    let order = f.order;
    if f.shell {
        let (_, axes) = face_nodes(order, f.cellnum, fe);
        return face_rotation(order, x, axes);
    }
    let p = [0.5; 3];
    let mut mat = [0.0; 9];
    let mut idx = 0;
    for i in 0..=order {
        for j in 0..=order {
            for kk in 0..=order {
                let g = [
                    dphi(p[0], i, order) * phi(p[1], j, order) * phi(p[2], kk, order),
                    phi(p[0], i, order) * dphi(p[1], j, order) * phi(p[2], kk, order),
                    phi(p[0], i, order) * phi(p[1], j, order) * dphi(p[2], kk, order),
                ];
                for r in 0..3 {
                    for c in 0..3 {
                        mat[3 * r + c] += x[idx][r] * g[c];
                    }
                }
                idx += 1;
            }
        }
    }
    let mut q = [1.0, 0.0, 0.0, 0.0];
    mat2rot(&mut q, &mat);
    quat_neg(q)
}

/// The nodes' world positions and velocities, a shell's interior from
/// its boundary (`mju_flexGatherState`).
pub fn node_state(m: &Model, d: &Data, fi: usize, vel: bool) -> (Vec<V3>, Vec<V3>) {
    let f = &m.flexes[fi];
    let mut x = node_xpos(m, d, fi);
    let mut v: Vec<V3> = if vel {
        (0..x.len())
            .map(|i| {
                let b = f.nodebody[i];
                let o = super::sensor::object_velocity(m, d, Obj::Body(b), false);
                add([o[3], o[4], o[5]], cross([o[0], o[1], o[2]], sub(x[i], d.xipos[b])))
            })
            .collect()
    } else {
        Vec::new()
    };
    if f.shell {
        let o = f.order;
        let (nx, ny, nz) = (f.cellnum[0] * o + 1, f.cellnum[1] * o + 1, f.cellnum[2] * o + 1);
        tfi_interior(&mut x, nx, ny, nz);
        if vel {
            tfi_interior(&mut v, nx, ny, nz);
        }
    }
    (x, v)
}

/// The nodes' world positions.
pub fn node_xpos(m: &Model, d: &Data, fi: usize) -> Vec<V3> {
    let f = &m.flexes[fi];
    let _ = m;
    f.nodebody
        .iter()
        .zip(&f.node)
        .map(|(&b, &n)| {
            if n == [0.0; 3] {
                d.xpos[b]
            } else {
                add(mat_vec(&d.xmat[b], n), d.xpos[b])
            }
        })
        .collect()
}

/// `mju_flexPhi`, `mju_flexDphi`: the 1D shape functions and slopes.
pub fn phi(s: f64, i: usize, order: usize) -> f64 {
    if order == 1 {
        return if i == 0 { 1.0 - s } else { s };
    }
    match i {
        0 => 2.0 * s * s - 3.0 * s + 1.0,
        1 => 4.0 * (s - s * s),
        _ => 2.0 * s * s - s,
    }
}

pub fn dphi(s: f64, i: usize, order: usize) -> f64 {
    if order == 1 {
        return if i == 0 { -1.0 } else { 1.0 };
    }
    match i {
        0 => 4.0 * s - 3.0,
        1 => 4.0 * (1.0 - 2.0 * s),
        _ => 4.0 * s - 1.0,
    }
}

/// `mju_cellLookup`: a point's cell-local coordinates and its cell's
/// nodes.
pub fn cell_lookup(coord: V3, cellnum: [usize; 3], order: usize) -> (V3, Vec<usize>) {
    let mut c = [0usize; 3];
    let mut local = [0.0; 3];
    for k in 0..3 {
        let n = cellnum[k] as i64;
        let ci = ((coord[k] * n as f64).floor() as i64).min(n - 1).max(0);
        c[k] = ci as usize;
        local[k] = (coord[k] * n as f64 - ci as f64).clamp(0.0, 1.0);
    }
    let (ny, nz) = (cellnum[1] * order + 1, cellnum[2] * order + 1);
    let mut idx = Vec::with_capacity((order + 1).pow(3));
    for li in 0..=order {
        let gi = c[0] * order + li;
        for lj in 0..=order {
            let gj = c[1] * order + lj;
            for lk in 0..=order {
                idx.push(gi * ny * nz + gj * nz + c[2] * order + lk);
            }
        }
    }
    (local, idx)
}

/// `mju_evalBasisArray`: every node's shape function at `x`.
pub fn basis_array(x: V3, order: usize) -> Vec<f64> {
    let p: Vec<Vec<f64>> = (0..3)
        .map(|d| {
            (0..=order)
                .map(|i| {
                    if order == 1 {
                        if i == 0 {
                            1.0 - x[d]
                        } else {
                            x[d]
                        }
                    } else {
                        phi(x[d], i, 2)
                    }
                })
                .collect()
        })
        .collect();
    let mut out = Vec::with_capacity((order + 1).pow(3));
    for i0 in 0..=order {
        let w0 = p[0][i0];
        for i1 in 0..=order {
            let w01 = w0 * p[1][i1];
            for i2 in 0..=order {
                out.push(w01 * p[2][i2]);
            }
        }
    }
    out
}

/// The nodes a point of an interpolated flex moves with and their
/// weights (`mj_vertBodyWeight`): the point's coordinates from its
/// vertices' (by absolute weight), the shape functions of its cell's
/// nodes there, those under `1e-5` left out, a body met twice summed.
pub fn node_weights(f: &Flex, verts: &[(usize, f64)]) -> Vec<(usize, f64)> {
    let mut coord = [0.0; 3];
    for &(v, w) in verts {
        coord = add_scl(coord, f.vert0[v], w.abs());
    }
    let (local, idx) = cell_lookup(coord, f.cellnum, f.order);
    let basis = basis_array(local, f.order);
    let mut out: Vec<(usize, f64)> = Vec::new();
    let add_w = |out: &mut Vec<(usize, f64)>, b: usize, w: f64| {
        if let Some(e) = out.iter_mut().find(|e| e.0 == b) {
            e.1 += w;
        } else {
            out.push((b, w));
        }
    };
    let o = f.order;
    let (nx, ny, nz) = (f.cellnum[0] * o + 1, f.cellnum[1] * o + 1, f.cellnum[2] * o + 1);
    for (j, &n) in idx.iter().enumerate() {
        let w = basis[j];
        if w < 1e-5 {
            continue;
        }
        // A shell's interior node: onto the boundary by its TFI weights
        // (`mju_shellTFIWeights`).
        if f.shell {
            let (k, rest) = (n % nz, n / nz);
            let (jj, i) = (rest % ny, rest / ny);
            if i > 0 && i < nx - 1 && jj > 0 && jj < ny - 1 && k > 0 && k < nz - 1 {
                let (s, t, u) = (i as f64 / (nx - 1) as f64, jj as f64 / (ny - 1) as f64, k as f64 / (nz - 1) as f64);
                let nb = |a: usize, b2: usize, c: usize| f.nodebody[a * ny * nz + b2 * nz + c];
                let (mx, my, mz) = (nx - 1, ny - 1, nz - 1);
                for (bb, ww) in [
                    (nb(0, jj, k), w * (1.0 - s)),
                    (nb(mx, jj, k), w * s),
                    (nb(i, 0, k), w * (1.0 - t)),
                    (nb(i, my, k), w * t),
                    (nb(i, jj, 0), w * (1.0 - u)),
                    (nb(i, jj, mz), w * u),
                    (nb(i, 0, 0), -w * (1.0 - t) * (1.0 - u)),
                    (nb(i, 0, mz), -w * (1.0 - t) * u),
                    (nb(i, my, 0), -w * t * (1.0 - u)),
                    (nb(i, my, mz), -w * t * u),
                    (nb(0, jj, 0), -w * (1.0 - s) * (1.0 - u)),
                    (nb(0, jj, mz), -w * (1.0 - s) * u),
                    (nb(mx, jj, 0), -w * s * (1.0 - u)),
                    (nb(mx, jj, mz), -w * s * u),
                    (nb(0, 0, k), -w * (1.0 - s) * (1.0 - t)),
                    (nb(0, my, k), -w * (1.0 - s) * t),
                    (nb(mx, 0, k), -w * s * (1.0 - t)),
                    (nb(mx, my, k), -w * s * t),
                    (nb(0, 0, 0), w * (1.0 - s) * (1.0 - t) * (1.0 - u)),
                    (nb(0, 0, mz), w * (1.0 - s) * (1.0 - t) * u),
                    (nb(0, my, 0), w * (1.0 - s) * t * (1.0 - u)),
                    (nb(0, my, mz), w * (1.0 - s) * t * u),
                    (nb(mx, 0, 0), w * s * (1.0 - t) * (1.0 - u)),
                    (nb(mx, 0, mz), w * s * (1.0 - t) * u),
                    (nb(mx, my, 0), w * s * t * (1.0 - u)),
                    (nb(mx, my, mz), w * s * t * u),
                ] {
                    add_w(&mut out, bb, ww);
                }
                continue;
            }
        }
        add_w(&mut out, f.nodebody[n], w);
    }
    out
}

/// `mju_mulMatMat322`: a 3×2 matrix times a 2×2.
fn mul322(a: &[f64; 6], b: &[f64; 4]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2],
        a[4] * b[1] + a[5] * b[3],
    ]
}

/// The shapes: elements turned outward, edges, flaps, layers, hierarchy,
/// stiffness and bending (`mjCFlex::Compile`).
fn finish_shape(m: &mut Model, d: &Data) {
    for fi in 0..m.flexes.len() {
        if m.flexes[fi].compiled {
            continue;
        }
        let pos = vert_xpos(m, d, fi);
        let nodexpos = if m.flexes[fi].order > 0 {
            node_xpos(m, d, fi)
        } else {
            Vec::new()
        };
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
        // Interpolated: the grid's own frame (`ComputeUnrotatedNodePositions`),
        // the vertices' coordinates in its box, each cell's stiffness.
        if f.order > 0 {
            // A raw flex's empty cells come from its vertices
            // (`ComputeCellEmpty`, volume mode only).
            let [cx, cy, cz] = f.cellnum;
            if !f.exact.raw_bodies.is_empty() && !f.shell && f.cell_empty.is_empty() && cx * cy * cz > 1 {
                f.cell_empty = cell_empty_of(&pos, &f.elem, dim, f.cellnum);
            }
            interp_rest(f, &nodexpos, &pos);
        }
        // Unit coordinates in the reference box (`vert0_`, `size`).
        else if let Some(root) = f.bvh.aabb.first() {
            f.size = [root[3] - f.radius, root[4] - f.radius, root[5] - f.radius];
            f.vert0 = pos
                .iter()
                .map(|p| {
                    [0, 1, 2].map(|k| {
                        if f.size[k] > MINVAL {
                            (p[k] - root[k]) / (2.0 * f.size[k]) + 0.5
                        } else {
                            0.5
                        }
                    })
                })
                .collect();
        }
        // Elasticity.
        let ex = f.exact.clone();
        f.stiffness.clear();
        f.bending.clear();
        if ex.young > 0.0 && f.order == 0 {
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
        {
            let f = &m.flexes[fi];
            if f.dim == 2 && f.edge_equality == 2 && !f.rigid && !f.vertmetric.is_empty() {
                vert_strain(m, d, fi);
            }
        }
        let f = &m.flexes[fi];
        // No edges for an interpolated flex (`mj_flex`).
        if f.rigid || f.order > 0 {
            continue;
        }
        let skip = f.edge_equality == 0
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
        if f.rigid || f.order > 0 {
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

/// `mju_mat2Rot`: the rotation nearest a matrix, refined from `quat` by
/// Müller et al.'s iteration.
fn mat2rot(quat: &mut Q4, mat: &[f64; 9]) {
    let c1 = [mat[0], mat[3], mat[6]];
    let c2 = [mat[1], mat[4], mat[7]];
    let c3 = [mat[2], mat[5], mat[8]];
    for _ in 0..500 {
        let rot = quat_to_mat(*quat);
        let r1 = [rot[0], rot[3], rot[6]];
        let r2 = [rot[1], rot[4], rot[7]];
        let r3 = [rot[2], rot[5], rot[8]];
        let mut omega = add(cross(r1, c1), cross(r2, c2));
        omega = add(omega, cross(r3, c3));
        let den = (dot(r1, c1) + dot(r2, c2) + dot(r3, c3)).abs() + MINVAL;
        omega = scl(omega, 1.0 / den);
        let w = normalize(&mut omega);
        if w < 1e-9 {
            break;
        }
        let qrot = axis_angle_quat(omega, w);
        *quat = quat_mul(qrot, *quat);
        quat_normalize(quat);
    }
}

/// An interpolated flex's elastic forces (`mj_flexPassiveInterp`, volume):
/// each cell's nodes turned into its corotated frame (the rotation of its
/// deformation gradient at the centre), `K·(x − x0)` and `K·v` there,
/// turned back and gathered onto the nodes.
fn passive_interp(m: &Model, d: &mut Data, fi: usize, spring: bool, damper: bool) {
    let f = &m.flexes[fi];
    // (A strain equality's modes are no stiffness.)
    if f.cell_stiffness.is_empty() || f.cell_stiffness[0][0] == 0.0 || f.edge_equality == 3 {
        return;
    }
    let order = f.order;
    let [_cx, cy, cz] = f.cellnum;
    let (ny, nz) = (cy * order + 1, cz * order + 1);
    let npe = if f.shell { (order + 1).pow(2) } else { (order + 1).pow(3) };
    let nnode = f.nodebody.len();
    let (xpos_g, vel_g) = node_state(m, d, fi, true);
    let mut frc_g = vec![[0.0; 3]; nnode];
    let mut dmp_g = vec![[0.0; 3]; nnode];
    for (fe, k) in f.cell_stiffness.iter().enumerate() {
        if k[0] == 0.0 {
            continue;
        }
        let (gidx, quat) = if f.shell {
            let (gidx, axes) = face_nodes(order, f.cellnum, fe);
            let xc: Vec<V3> = gidx.iter().map(|&g| xpos_g[g]).collect();
            (gidx.clone(), face_rotation(order, &xc, axes))
        } else {
            let (ci, cj, ck) = (fe / (cy * cz), (fe / cz) % cy, fe % cz);
            let mut gidx = Vec::with_capacity(npe);
            for li in 0..=order {
                for lj in 0..=order {
                    for lk in 0..=order {
                        gidx.push((ci * order + li) * ny * nz + (cj * order + lj) * nz + ck * order + lk);
                    }
                }
            }
            let xc: Vec<V3> = gidx.iter().map(|&g| xpos_g[g]).collect();
            // The deformation gradient at the centre (`mju_defGradient`).
            let p = [0.5; 3];
            let mut mat = [0.0; 9];
            let mut idx = 0;
            for i in 0..=order {
                for j in 0..=order {
                    for kk in 0..=order {
                        let g = [
                            dphi(p[0], i, order) * phi(p[1], j, order) * phi(p[2], kk, order),
                            phi(p[0], i, order) * dphi(p[1], j, order) * phi(p[2], kk, order),
                            phi(p[0], i, order) * phi(p[1], j, order) * dphi(p[2], kk, order),
                        ];
                        for r in 0..3 {
                            for c in 0..3 {
                                mat[3 * r + c] += xc[idx][r] * g[c];
                            }
                        }
                        idx += 1;
                    }
                }
            }
            let mut quat = [1.0, 0.0, 0.0, 0.0];
            mat2rot(&mut quat, &mat);
            (gidx, quat_neg(quat))
        };
        let xc: Vec<V3> = gidx.iter().map(|&g| xpos_g[g]).collect();
        let n3 = 3 * npe;
        let mut displ = vec![0.0; n3];
        let mut vel = vec![0.0; n3];
        for n in 0..npe {
            let x = rot_vec_quat(xc[n], quat);
            let v = rot_vec_quat(vel_g[gidx[n]], quat);
            let x0 = f.node0[gidx[n]];
            for c in 0..3 {
                displ[3 * n + c] = x[c] + x0[c] * -1.0;
                vel[3 * n + c] = v[c];
            }
        }
        let back = quat_neg(quat);
        for n in 0..npe {
            let row = |v: &[f64], r: usize| mj_dot(&k[r * n3..(r + 1) * n3], v, n3);
            if spring {
                let frc = [
                    row(&displ, 3 * n),
                    row(&displ, 3 * n + 1),
                    row(&displ, 3 * n + 2),
                ];
                frc_g[gidx[n]] = add(frc_g[gidx[n]], rot_vec_quat(frc, back));
            }
            if damper {
                let dmp = [row(&vel, 3 * n), row(&vel, 3 * n + 1), row(&vel, 3 * n + 2)];
                dmp_g[gidx[n]] = add(dmp_g[gidx[n]], rot_vec_quat(dmp, back));
            }
        }
    }
    let damping = f.damping;
    let mut sp = std::mem::take(&mut d.qfrc_spring);
    let mut dm = std::mem::take(&mut d.qfrc_damper);
    for i in 0..nnode {
        dmp_g[i] = scl(dmp_g[i], damping);
        let b = f.nodebody[i];
        if m.bodies[b].dofnum > 0 && f.node[i] == [0.0; 3] {
            let adr = m.bodies[b].dofadr;
            if spring {
                let l = mat_t_vec(&d.xmat[b], frc_g[i]);
                for c in 0..3 {
                    sp[adr + c] += l[c];
                }
            }
            if damper {
                let l = mat_t_vec(&d.xmat[b], dmp_g[i]);
                for c in 0..3 {
                    dm[adr + c] += l[c];
                }
            }
        } else {
            if spring {
                super::smooth::apply_ft(m, d, frc_g[i], [0.0; 3], xpos_g[i], b, &mut sp);
            }
            if damper {
                super::smooth::apply_ft(m, d, dmp_g[i], [0.0; 3], xpos_g[i], b, &mut dm);
            }
        }
    }
    d.qfrc_spring = sp;
    d.qfrc_damper = dm;
}

/// An interpolated shell's bending (`mj_flexPassiveBendInterp`): at each
/// edge between face quads, the jump in unit normal against its rest
/// jump (turned by the two faces' average corotation), pushed back onto
/// both faces' nodes. (MuJoCo has no bending damping for shells.)
fn shell_bend(m: &Model, d: &mut Data, fi: usize, spring: bool) {
    let f = &m.flexes[fi];
    let b = &f.shell_bending;
    if b.is_empty() || b[0] == 0.0 {
        return;
    }
    let nedge = b[0] as usize;
    let order = f.order;
    let [cx, cy, cz] = f.cellnum;
    let nfaces = 2 * (cy * cz + cx * cz + cx * cy);
    let (xpos_g, _) = node_state(m, d, fi, false);
    let nnode = f.nodebody.len();
    let mut frc_g = vec![[0.0; 3]; nnode];
    let faces: Vec<(Vec<usize>, Vec<V3>, Q4)> = (0..nfaces)
        .map(|fe| {
            let (g, axes) = face_nodes(order, f.cellnum, fe);
            let x: Vec<V3> = g.iter().map(|&k| xpos_g[k]).collect();
            let q = face_rotation(order, &x, axes);
            (g, x, q)
        })
        .collect();
    let dphi2 = |s0: f64, l0: usize, s1: f64, l1: usize, dir: usize| {
        if dir == 0 {
            dphi(s0, l0, order) * phi(s1, l1, order)
        } else {
            phi(s0, l0, order) * dphi(s1, l1, order)
        }
    };
    for e in 0..nedge {
        let ed = &b[1 + 10 * e..1 + 10 * (e + 1)];
        let (fa, fb) = (ed[0] as usize, ed[1] as usize);
        let (la, lb) = ([ed[2], ed[3]], [ed[4], ed[5]]);
        let stiffness = ed[6];
        let dn0 = [ed[7], ed[8], ed[9]];
        if stiffness == 0.0 {
            continue;
        }
        let (ga, xa, mut qa) = (&faces[fa].0, &faces[fa].1, faces[fa].2);
        let (gb, xb, mut qb) = (&faces[fb].0, &faces[fb].1, faces[fb].2);
        let (mut na, t1a, t2a) = face_frame(order, xa, la);
        let (mut nb, t1b, t2b) = face_frame(order, xb, lb);
        let (lna, lnb) = (norm(na), norm(nb));
        if lna < MINVAL || lnb < MINVAL {
            continue;
        }
        let (ia, ib) = (1.0 / lna, 1.0 / lnb);
        na = [na[0] * ia, na[1] * ia, na[2] * ia];
        nb = [nb[0] * ib, nb[1] * ib, nb[2] * ib];
        if mj_dot(&qa, &qb, 4) < 0.0 {
            qb = qb.map(|x| x * -1.0);
        }
        let _ = &mut qa;
        let mut qavg = [qa[0] + qb[0], qa[1] + qb[1], qa[2] + qb[2], qa[3] + qb[3]];
        // `mju_normalize`.
        let nq = mj_dot(&qavg, &qavg, 4).sqrt();
        if nq < MINVAL {
            qavg = [1.0, 0.0, 0.0, 0.0];
        } else {
            let inv = 1.0 / nq;
            qavg = qavg.map(|x| x * inv);
        }
        let qavg = quat_neg(qavg);
        let dn0r = rot_vec_quat(dn0, qavg);
        let mut r = sub(na, nb);
        r[0] -= dn0r[0];
        r[1] -= dn0r[1];
        r[2] -= dn0r[2];
        if !spring {
            continue;
        }
        let da = dot(na, r);
        let wa = [(r[0] - na[0] * da) * ia, (r[1] - na[1] * da) * ia, (r[2] - na[2] * da) * ia];
        let db = dot(nb, r);
        let wb = [(r[0] - nb[0] * db) * ib, (r[1] - nb[1] * db) * ib, (r[2] - nb[2] * db) * ib];
        let (wat2, wat1) = (cross(wa, t2a), cross(wa, t1a));
        let (wbt2, wbt1) = (cross(wb, t2b), cross(wb, t1b));
        let mut idx = 0;
        for l0 in 0..=order {
            for l1 in 0..=order {
                let g0 = dphi2(la[0], l0, la[1], l1, 0);
                let g1 = dphi2(la[0], l0, la[1], l1, 1);
                let gi = ga[idx];
                for j in 0..3 {
                    frc_g[gi][j] += stiffness * (g0 * wat2[j] - g1 * wat1[j]);
                }
                idx += 1;
            }
        }
        idx = 0;
        for l0 in 0..=order {
            for l1 in 0..=order {
                let g0 = dphi2(lb[0], l0, lb[1], l1, 0);
                let g1 = dphi2(lb[0], l0, lb[1], l1, 1);
                let gi = gb[idx];
                for j in 0..3 {
                    frc_g[gi][j] -= stiffness * (g0 * wbt2[j] - g1 * wbt1[j]);
                }
                idx += 1;
            }
        }
    }
    let mut sp = std::mem::take(&mut d.qfrc_spring);
    for i in 0..nnode {
        let bd = f.nodebody[i];
        if m.bodies[bd].dofnum > 0 && f.node[i] == [0.0; 3] {
            let l = mat_t_vec(&d.xmat[bd], frc_g[i]);
            let adr = m.bodies[bd].dofadr;
            for c in 0..3 {
                sp[adr + c] += l[c];
            }
        } else {
            super::smooth::apply_ft(m, d, frc_g[i], [0.0; 3], xpos_g[i], bd, &mut sp);
        }
    }
    d.qfrc_spring = sp;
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
        if f.order > 0 {
            passive_interp(m, d, fi, spring, damper);
            if f.shell {
                shell_bend(m, d, fi, spring);
            }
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
    if f.order > 0 && !f.vert0.is_empty() {
        let nodes = node_state(m, d, fi, false).0;
        return f
            .vert0
            .iter()
            .map(|c| {
                let (local, idx) = cell_lookup(*c, f.cellnum, f.order);
                let basis = basis_array(local, f.order);
                let mut res = [0.0; 3];
                for (j, &n) in idx.iter().enumerate() {
                    res = add_scl(res, nodes[n], basis[j]);
                }
                res
            })
            .collect();
    }
    (0..f.vertbody.len())
        .map(|i| {
            let b = f.vertbody[i];
            let v = f.vert[i];
            if (f.centered && f.order == 0) || v == [0.0; 3] {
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
        layer = (0..nelem)
            .map(|e| if border[e] { 0 } else { nelem + 1 })
            .collect();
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
