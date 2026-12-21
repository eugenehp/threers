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
    /// A 1D rod's `flex_bending`: the record count, then
    /// `mjROD_HINGE_SIZE` numbers per hinge (see [`super::rod`]).
    pub rod: Vec<f64>,
    pub edge_stiffness: f64,
    pub edge_damping: f64,
    pub damping: f64,
    /// A particle flex's SPH fluid viscosity (`flex_viscosity`; from the
    /// spec or an MJB file, MJCF having no attribute for it).
    pub viscosity: f64,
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
    /// A solid's boundary triangles (`flex_shell`).
    pub shell_tri: Vec<[usize; 3]>,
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
    /// The FCM multipliers of each cut cell's composite Gauss points
    /// (`cell_alphas`; none for a full cell), and what the flexcomp's own
    /// `ComputeCellEmpty` left in MuJoCo's cache for the compile to find.
    pub cell_alphas: Vec<Vec<f64>>,
    pub fcm_cache: super::flex_fcm::Cache,
    /// Each vertex's active cell (`flex_vertcell`; volume mode).
    pub vertcell: Vec<usize>,
    pub cell_stiffness: Vec<Vec<f64>>,
    /// An interpolated shell (`flex_interp < 0`): boundary nodes only,
    /// shrink-wrapped onto the mesh and triangulated into a cage whose
    /// triangles carry `stiffness` (21 each) and `bending` (the cage
    /// edges' rest angles, then 6 per triangle).
    pub shell: bool,
    pub cage: Option<super::flex_cage::Cage>,
    pub shell_bending: Vec<f64>,
    /// `flex_plasticmode`: 1 bending yields, 2 stretching does (see
    /// [`super::flex_plastic`]).
    pub plastic_mode: u8,
    /// What MuJoCo's compiler would reject the flex for, found while
    /// finishing it (reported by `Model::compile`).
    pub error: Option<String>,
    /// It came compiled (an MJB file): its elements, edges, stiffness and
    /// hierarchy are MuJoCo's own, not worked out again.
    pub compiled: bool,
}

impl Flex {
    /// Its tetrahedra are stable neo-Hookean: the first one's record has the
    /// cubic coefficient.
    pub fn neo_hookean(&self) -> bool {
        self.dim == 3
            && self.order == 0
            && self.cage.is_none()
            && self.stiffness.get(21).is_some_and(|k| *k != 0.0)
    }

    /// `mj_effFlexViscPossible`: a particle flex with SPH viscosity.
    pub fn visc_possible(&self) -> bool {
        !self.rigid && self.dim == 0 && self.viscosity > 0.0
    }

    /// `mj_effFlexPossible`: the flex has terms in the metric.
    pub fn possible(&self) -> bool {
        self.stiff_possible() || self.visc_possible()
    }

    /// `mj_effFlexStiffPossible`: the flex is a rod that bends, carries
    /// stretch stiffness (the strain equality keeps its eigenmodes there
    /// instead) or a bending record that is not all zero.
    pub fn stiff_possible(&self) -> bool {
        if self.rigid {
            return false;
        }
        if self.dim == 1 {
            return !self.rod.is_empty();
        }
        if let Some(c) = &self.cage {
            return (self.edge_equality != 3
                && self.stiffness.chunks_exact(21).any(|k| k[0] != 0.0))
                || self.bending.iter().skip(c.edges.len()).any(|x| *x != 0.0);
        }
        if self.order > 0 {
            return self.edge_equality != 3
                && self
                    .cell_stiffness
                    .iter()
                    .any(|k| k.first().is_some_and(|x| *x != 0.0));
        }
        if self.edge_equality != 3 && self.stiffness.first().is_some_and(|k| *k != 0.0) {
            return true;
        }
        self.dim == 2
            && self.bending.len() > self.edges.len()
            && self.bending[self.edges.len()..].iter().any(|x| *x != 0.0)
    }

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
    /// What this flexcomp's `ComputeCellEmpty` put in MuJoCo's cache.
    pub fcm_cache: super::flex_fcm::Cache,
    pub shell: bool,
    /// What `mjCFlexcomp::Make` would reject the flexcomp for.
    pub error: Option<String>,
    pub rigid: bool,
    pub centered: bool,
    /// The vertex bodies' mass and moment of inertia (`mass / npnt`,
    /// `inertiabox`).
    pub bodymass: f64,
    pub bodyinertia: f64,
    pub first_body: usize,
    pub nbody: usize,
    /// A 1D elastic rod's per-edge twist bodies (robot body indices), the
    /// world's children, and their moment of inertia.
    pub twist: Vec<usize>,
    pub twist_inertia: f64,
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
    if nb == 0 {
        return (out, plans);
    }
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
    // (MuJoCo's cache of FCM results, as far as one model fills it.)
    let fcm_cache = std::cell::RefCell::new(super::flex_fcm::Cache::new());
    let add_flex = |fi: usize,
                    out: &mut RobotModel,
                    map: &[usize],
                    plans: &mut Vec<Plan>,
                    twists: &mut Vec<(usize, RobotBody)>| {
        let f = &robot.flexes[fi];
        let ex = f.exact.as_deref().unwrap();
        if ex.dof >= 3 {
            plans.push(expand_interp(f, ex, out, map, &mut fcm_cache.borrow_mut()));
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
        // Per-edge twist bodies, each a hinge, for an open elastic rod:
        // the world's children, added once the flexcomp's own bodies are
        // (`mjCFlexcomp::Make`). A clamped first edge (both points
        // pinned) has none, nor a clamped last edge of a rod of three
        // edges or more.
        let mut twist_inertia = 0.0;
        if f.dim == 1 && !rigid && ex.dof == 0 && ex.young > 0.0 {
            if let Some(chain) = super::rod::open_chain_elem(npnt, &elements) {
                let nedge = chain.len() - 1;
                let root_clamped = pinned[chain[0]] && pinned[chain[1]];
                let tail_clamped = nedge >= 3 && pinned[chain[nedge - 1]] && pinned[chain[nedge]];
                let polar = if ex.section == 1 {
                    (ex.sectionsize[0] * ex.sectionsize[0] + ex.sectionsize[1] * ex.sectionsize[1])
                        / 3.0
                } else {
                    ex.radius * ex.radius / 2.0
                };
                let edgemass = ex.mass / nedge as f64;
                let inertia = if edgemass * polar > MINVAL {
                    edgemass * polar
                } else {
                    bodymass
                };
                twist_inertia = f64::max(1e-9, inertia);
                let e_start = if root_clamped { 1 } else { 0 };
                let e_end = if tail_clamped { nedge - 1 } else { nedge };
                for e in e_start..e_end {
                    let name = if e < nedge - 1 {
                        format!("{}_twist_{e}", f.name)
                    } else {
                        format!("{}_twist", f.name)
                    };
                    let mut tb = RobotBody {
                        name: name.clone(),
                        parent: Some(0),
                        ..Default::default()
                    };
                    tb.pose.exact = Some([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
                    let mut j = RobotJoint::new(name, RobotJointKind::Hinge);
                    j.axis = threers::math::Vector3::new(1.0, 0.0, 0.0);
                    j.axis_exact = Some([1.0, 0.0, 0.0]);
                    tb.joints.push(j);
                    twists.push((fi, tb));
                }
            }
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
            fcm_cache: Vec::new(),
            shell: false,
            error: None,
            rigid,
            centered,
            bodymass,
            bodyinertia,
            first_body: first,
            nbody: out.bodies.len() - first,
            twist: Vec::new(),
            twist_inertia,
        });
    };
    // Depth first, as the bodies are listed: each body, then its children
    // with its flexcomps' bodies at their places among them.
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    map[0] = 0;
    out.bodies.push(robot.bodies[0].clone());
    // Twist bodies wait until the walk is back at the world, whose
    // children they are: after the subtree their flexcomp stood in.
    let mut twists: Vec<(usize, RobotBody)> = Vec::new();
    let flush =
        |out: &mut RobotModel, plans: &mut Vec<Plan>, twists: &mut Vec<(usize, RobotBody)>| {
            for (fi, body) in twists.drain(..) {
                let plan = plans.iter_mut().find(|p| p.flex == fi).unwrap();
                plan.twist.push(out.bodies.len());
                out.bodies.push(body);
            }
        };
    while let Some((i, slot)) = stack.pop() {
        let kids = &children[i];
        if i == 0 {
            flush(&mut out, &mut plans, &mut twists);
        }
        for fi in 0..robot.flexes.len() {
            let f = &robot.flexes[fi];
            if f.body == i && expanded(fi) {
                let at = f.exact.as_deref().unwrap().bodies_before.min(kids.len());
                if at == slot {
                    add_flex(fi, &mut out, &map, &mut plans, &mut twists);
                    if i == 0 {
                        flush(&mut out, &mut plans, &mut twists);
                    }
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
        nb + plans.iter().map(|p| p.nbody + p.twist.len()).sum::<usize>(),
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
        let order = if !interp {
            0
        } else if ex.dof == 3 {
            1
        } else {
            2
        };
        let nn = ex.raw_nodes.len();
        plans.push(Plan {
            flex: fi,
            vertbody: (0..nvert).map(body).collect(),
            vert: ex.points.clone(),
            elements: f.elements.iter().flatten().copied().collect(),
            masses: Vec::new(),
            order,
            cellnum: if interp {
                ex.cellcount.map(|c| c as usize)
            } else {
                [0; 3]
            },
            nodebody: ex.raw_nodes.iter().map(|&b| map[b]).collect(),
            node: if centered || ex.raw_node.len() != nn {
                vec![[0.0; 3]; nn]
            } else {
                ex.raw_node.clone()
            },
            cell_empty: Vec::new(),
            fcm_cache: Vec::new(),
            shell: interp && f.elastic2d != 0,
            error: None,
            rigid,
            centered,
            bodymass: 0.0,
            bodyinertia: 0.0,
            first_body: out.bodies.len(),
            nbody: 0,
            twist: Vec::new(),
            twist_inertia: 0.0,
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
/// each three slides, their masses by node (`NodeMassWeight`: the
/// lumped weights, a cut cell's by its FCM quadrature) scaled to the
/// flex's; the vertices stay on the parent,
/// moved by the nodes through the shape functions.
fn expand_interp(
    f: &threers::loaders::robot::RobotFlex,
    ex: &threers::loaders::robot::FlexExact,
    out: &mut RobotModel,
    map: &[usize],
    cache: &mut super::flex_fcm::Cache,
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
    // The pins are of nodes.
    let mut pinned = vec![ex.rigid; npnt.max(nnode)];
    if !ex.rigid {
        for &p in &f.pinned {
            if p < nnode {
                pinned[p] = true;
            }
        }
    }
    let nopin = !pinned[..nnode].iter().any(|&p| p);
    let mut centered = !ex.rigid && nopin;
    // A shell (`elastic2d`) is a cage: the box's boundary nodes alone,
    // shrink-wrapped onto the mesh's surface, each with the mass of its
    // share of the wrapped quads' area.
    let shell = f.elastic2d != 0;
    let mut error = None;
    if shell && order == 2 {
        error = Some(
            "dof='quadratic' is not supported with elastic2d; use dof='trilinear' with a finer cellcount".to_string(),
        );
    } else if shell && ex.edge_equality == 3 {
        error = Some(
            "equality='strain' is not supported for interpolated shells (elastic2d != 'none'); use elastic2d='both' instead"
                .to_string(),
        );
    }
    let mut cell_empty: Vec<bool> = Vec::new();
    let mut fcm = super::flex_fcm::Fcm::default();
    let mut fcm_added = super::flex_fcm::Cache::new();
    let mut cage_pos: Vec<V3> = Vec::new();
    let mut grid_to_cage: Vec<i64> = Vec::new();
    let mut node_area: Vec<f64> = Vec::new();
    if shell {
        let surf_tris = super::flex_cage::boundary_triangles(f.dim, &elements);
        let (pos, cage_quads, g2c) =
            super::flex_cage::shrink_wrap(nx, ny, nz, &minmax, points, &surf_tris);
        node_area = vec![0.0; pos.len()];
        for q in &cage_quads {
            let (p0, p1, p2, p3) = (pos[q[0]], pos[q[1]], pos[q[2]], pos[q[3]]);
            let cr = cross(sub(p2, p0), sub(p3, p1));
            let qa = 0.5 * dot(cr, cr).sqrt();
            for k in 0..4 {
                node_area[q[k]] += 0.25 * qa;
            }
        }
        cage_pos = pos;
        grid_to_cage = g2c;
    } else {
        // Empty cells and the cut cells' quadrature (`MarkEmptyCells`:
        // `ComputeCellEmpty` on the points in the box that carries the nodes).
        let ncached = cache.len();
        fcm = super::flex_fcm::cached(cache, points, &elements, f.dim, &minmax, cell, order);
        fcm_added = cache[ncached..].to_vec();
        cell_empty = fcm.empty.clone();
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
    // (a shell's grid index counts where a boundary node is pinned)
    if centered && (0..nnode).any(|k| pinned[k] && (!shell || grid_to_cage[k] >= 0)) {
        centered = false;
    }
    let parent = map[f.body];
    let first = out.bodies.len();
    let (mut nodebody, mut node, mut masses) = (Vec::new(), Vec::new(), Vec::new());
    let mut k = 0;
    for gi in 0..nx {
        for gj in 0..ny {
            for gk in 0..nz {
                let s = gi as f64 / (cell[0] * order) as f64;
                let t = gj as f64 / (cell[1] * order) as f64;
                let u = gk as f64 / (cell[2] * order) as f64;
                let mut p = [
                    minmax[0] + s * (minmax[3] - minmax[0]),
                    minmax[1] + t * (minmax[4] - minmax[1]),
                    minmax[2] + u * (minmax[5] - minmax[2]),
                ];
                // A shell has no interior nodes; its boundary ones stand
                // where the cage was wrapped.
                let mut cage_node = None;
                if shell {
                    let c = grid_to_cage[k];
                    if c < 0 {
                        k += 1;
                        continue;
                    }
                    cage_node = Some(c as usize);
                    p = cage_pos[c as usize];
                }
                if pinned[k] {
                    nodebody.push(parent);
                    node.push(p);
                    k += 1;
                    continue;
                }
                // `NodeMassWeight` (volume); a cage node's wrapped area.
                let mass = match cage_node {
                    None => super::flex_fcm::node_mass_weight(&fcm, cell, order, [gi, gj, gk]),
                    Some(c) if node_area[c] > MINVAL => node_area[c],
                    Some(_) => 1.0,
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
        fcm_cache: fcm_added,
        shell,
        error,
        rigid: false,
        centered,
        bodymass: 0.0,
        bodyinertia: 0.0,
        first_body: first,
        nbody: out.bodies.len() - first,
        twist: Vec::new(),
        twist_inertia: 0.0,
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
            rod: Vec::new(),
            edge_stiffness: ex.edge_stiffness,
            edge_damping: ex.edge_damping,
            damping: ex.damping,
            viscosity: ex.viscosity,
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
            shell_tri: Vec::new(),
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
            cell_alphas: Vec::new(),
            fcm_cache: p.fcm_cache.clone(),
            vertcell: Vec::new(),
            cell_stiffness: Vec::new(),
            shell: p.shell,
            cage: None,
            shell_bending: Vec::new(),
            plastic_mode: 0,
            error: p.error.clone(),
            compiled: false,
        });
    }
    out
}

/// The vertices' positions at the model's pose; the elements turned
/// outward, the edges, flaps, stiffness and bending (`mjCFlex::Compile`).
pub fn finish(m: &mut Model, d: &Data) {
    for f in &mut m.flexes {
        if f.error.is_none() && !f.compiled {
            f.error = refusal(f);
        }
    }
    finish_shape(m, d);
    finish_rods(m, d);
    vert_metric(m);
    for f in &mut m.flexes {
        if !f.compiled {
            f.plastic_mode = super::flex_plastic::mode(f);
        }
    }
}

/// What `mjCFlex::Compile` rejects a flex's numbers for, and what is not
/// modelled here.
fn refusal(f: &Flex) -> Option<String> {
    let ex = &f.exact;
    let name = &f.name;
    let interpolated = f.order > 0;
    if !ex.adhesion.is_finite() || ex.adhesion < 0.0 {
        return Some(format!(
            "flex {name:?}: flex adhesion must be finite and non-negative"
        ));
    }
    if !f.viscosity.is_finite() || f.viscosity < 0.0 {
        return Some(format!(
            "flex {name:?}: fluid viscosity must be finite and non-negative"
        ));
    }
    if f.viscosity > 0.0 && f.dim != 0 {
        return Some(format!(
            "flex {name:?}: fluid viscosity is only supported for dim=0 flex"
        ));
    }
    if f.viscosity > 0.0 && f.rigid {
        return Some(format!(
            "flex {name:?}: fluid viscosity is not supported for rigid flex"
        ));
    }
    if ex.stressyield[0] < 0.0 || ex.stressyield[1] < 0.0 {
        return Some(format!("flex {name:?}: yield cannot be negative"));
    }
    if ex.stressyield[1] > 0.0 && f.elastic2d == 0 && (interpolated || (f.dim != 1 && f.dim != 2)) {
        return Some(format!(
            "flex {name:?}: bending yield requires a 1d rod or 2d shell flex"
        ));
    }
    if ex.shear < 0.0 {
        return Some(format!("flex {name:?}: shear modulus must be non-negative"));
    }
    if ex.young > 0.0 && ex.shear > 0.0 && f.elastic2d >= 2 && (f.dim == 2 || f.shell) {
        if ex.stressyield[0] > 0.0 {
            return Some(format!(
                "flex {name:?}: shear modulus of a 2d flex is not supported with stretching yield"
            ));
        }
        // The axes a given shear modulus is in: a cage has its own quads'.
        if !interpolated && ex.texcoord.is_empty() {
            return Some(format!(
                "flex {name:?}: shear modulus of a 2d flex requires texcoord, which defines the material axes"
            ));
        }
    }
    if ex.ipc {
        let circle = f.dim == 1 && ex.radius > 0.0 && ex.section == 0;
        if !interpolated && f.dim != 2 && !circle {
            return Some(format!(
                "flex {name:?}: ipc=\"true\" is only supported for dim=\"2\", interpolated dim=\"3\", \
                 and positive-radius circular dim=\"1\" flexes"
            ));
        }
    }
    None
}

/// A 1D flex's rod bending and torsion stiffness (`mjCFlex::Compile`):
/// the section's second moments and torsion constant, a hinge at every
/// vertex between two edges (`ComputeRodBending`), and the per-edge twist
/// hinges `<name>_twist_<e>` (`<name>_twist` the last edge's) bound by
/// name.
fn finish_rods(m: &mut Model, d: &Data) {
    for fi in 0..m.flexes.len() {
        let f = &m.flexes[fi];
        if f.compiled || f.dim != 1 || f.order > 0 || f.rigid || f.exact.young <= 0.0 {
            continue;
        }
        let ex = f.exact.clone();
        let name = f.name.clone();
        let pos = vert_xpos(m, d, fi);
        let (i1, i2, jj, psi0);
        if ex.section == 0 {
            if f.radius <= 0.0 {
                m.flexes[fi].error =
                    Some("1D flex elasticity with circle section requires positive radius".into());
                continue;
            }
            i1 = std::f64::consts::PI * f.radius.powf(4.0) / 4.0;
            i2 = i1;
            jj = 2.0 * i1;
            psi0 = 0.0;
        } else {
            if ex.sectionsize[0] <= 0.0 || ex.sectionsize[1] <= 0.0 {
                m.flexes[fi].error = Some(
                    "1D flex elasticity with box section requires positive sectionsize".into(),
                );
                continue;
            }
            // Half-sizes a >= b: I1 the weak axis, I2 the strong one; the
            // record keeps +b (psi0 = 0) or -b (psi0 = pi/2).
            let a = f64::max(ex.sectionsize[0], ex.sectionsize[1]);
            let b = f64::min(ex.sectionsize[0], ex.sectionsize[1]);
            i1 = 4.0 * a * b * b * b / 3.0;
            i2 = 4.0 * b * a * a * a / 3.0;
            jj = a * b * b * b * (16.0 / 3.0 - 3.36 * (b / a) * (1.0 - (b / a).powf(4.0) / 12.0));
            psi0 = if ex.sectionsize[0] < ex.sectionsize[1] {
                -b
            } else {
                b
            };
            // (`finish_shape` gave it its radius, b)
            let radius = ex.radius;
            if radius != 0.005 && (radius - b).abs() > 1e-6 * b.abs() {
                m.flexes[fi].error = Some(format!(
                    "flex {name:?}: 1D flex with box section uses the minor half-size of sectionsize as \
                     radius; remove radius or set it to that value ({b}, got {radius})"
                ));
                continue;
            }
        }
        // A twist body: a child of the world with that one joint, no
        // geoms and no children.
        let twist_joint = |jname: &str| -> Option<usize> {
            let j = m.joints.iter().position(|j| j.name == jname)?;
            let body = m.joints[j].body;
            (m.bodies[body].parent == 0
                && body != 0
                && m.bodies[body].jntnum == 1
                && !m.geoms.iter().any(|g| g.body == body)
                && !m.bodies.iter().skip(1).any(|c| c.parent == body))
            .then_some(j)
        };
        let has_twist = ["_twist", "_twist_0", "_twist_1"]
            .iter()
            .any(|s| twist_joint(&format!("{name}{s}")).is_some());
        let der_chain = ex.section == 1 || has_twist;
        let f = &m.flexes[fi];
        let g = if ex.shear > 0.0 {
            ex.shear
        } else {
            ex.young / (2.0 * (1.0 + ex.poisson))
        };
        let mut rod = Vec::new();
        match super::rod::compute_bending(
            &mut rod,
            &pos,
            &f.edges,
            ex.young * i1,
            ex.young * i2,
            g * jj,
            psi0,
            der_chain,
            f.elem.first().copied(),
        ) {
            Err(bad) => {
                m.flexes[fi].error = Some(format!("degenerate 1D flex hinge at vertex {bad}"));
                continue;
            }
            Ok(()) => {}
        }
        if rod[0] == 0.0 {
            rod.clear();
        }
        // The open chain's twist hinges, bound by name: every unclamped
        // edge has one or none does, and a free first edge's comes right
        // before the second's.
        let mut error = None;
        if der_chain {
            const H: usize = super::rod::HINGE;
            let nhinge = if rod.is_empty() { 0 } else { rod[0] as usize };
            let mut open_chain = nhinge > 0 && f.edges.len() == nhinge + 1;
            for h in 0..nhinge {
                if !open_chain {
                    break;
                }
                let hinge = &rod[1 + H * h..];
                if hinge[3] >= 0.0 {
                    open_chain = false;
                }
                if h > 0 {
                    let prev = &rod[1 + H * (h - 1)..];
                    if hinge[0] as i64 != prev[1] as i64 || hinge[1] as i64 != prev[2] as i64 {
                        open_chain = false;
                    }
                }
            }
            if open_chain {
                let last = &rod[1 + H * (nhinge - 1)..];
                if last[1] as i64 == rod[1] as i64 || last[2] as i64 == rod[1] as i64 {
                    open_chain = false;
                }
            }
            if ex.section == 1 && !open_chain {
                error =
                    Some("1D flex elasticity with box section requires an open chain".to_string());
            }
            let mut nbound = 0;
            if open_chain && error.is_none() {
                let last = &rod[1 + H * (nhinge - 1)..];
                let root_clamped = f.vertbody[rod[1] as usize] == f.vertbody[rod[2] as usize];
                let tail_clamped =
                    nhinge >= 2 && f.vertbody[last[1] as usize] == f.vertbody[last[2] as usize];
                let e_start = if root_clamped { 1 } else { 0 };
                let e_end = if tail_clamped { nhinge - 1 } else { nhinge };
                let twist_name = |e: usize| {
                    if e < nhinge {
                        format!("{name}_twist_{e}")
                    } else {
                        format!("{name}_twist")
                    }
                };
                let mut twist_id: Vec<Option<usize>> = vec![None; nhinge + 1];
                for e in 0..=nhinge {
                    let jname = twist_name(e);
                    let Some(j) = twist_joint(&jname) else {
                        continue;
                    };
                    if m.joints[j].ty != JointType::Hinge {
                        error = Some(format!("1D flex twist joint '{jname}' must be a hinge"));
                        break;
                    }
                    if e < e_start || e > e_end {
                        error = Some(format!(
                            "1D flex twist joint '{jname}' given for an edge clamped by its pinned vertices"
                        ));
                        break;
                    }
                    twist_id[e] = Some(j);
                    nbound += 1;
                }
                if nbound > 0 && error.is_none() {
                    for e in e_start..=e_end {
                        if twist_id[e].is_none() {
                            error = Some(format!(
                                "1D flex with per-edge twist joints is missing joint '{}'",
                                twist_name(e)
                            ));
                            break;
                        }
                    }
                    if error.is_none()
                        && e_start == 0
                        && twist_id[0].map(|j| j as i64) != twist_id[1].map(|j| j as i64 - 1)
                    {
                        error = Some(format!(
                            "1D flex twist joint '{}' must immediately precede the twist joint of the second edge",
                            twist_name(0)
                        ));
                    }
                    if error.is_none() {
                        for e in 1..=nhinge {
                            rod[1 + H * (e - 1) + 7] = twist_id[e].map_or(-1.0, |j| j as f64);
                        }
                    }
                }
                if ex.section == 1 && nbound == 0 && error.is_none() {
                    error = Some(format!(
                        "1D flex elasticity with box section requires per-edge twist joints {} (created by flexcomp with dof='full' for named open rods)",
                        twist_name(e_start)
                    ));
                }
            }
        }
        // Flex elasticity is not integrated implicitly under `implicit`
        // and `implicitfast` any more: MuJoCo's step raises an error there
        // (`mj_checkDiscrete`), and so does compiling here.
        if !rod.is_empty()
            && matches!(
                m.opt.integrator,
                threers::loaders::robot::Integrator::Implicit
                    | threers::loaders::robot::Integrator::ImplicitFast
            )
        {
            error = Some(
                "flex elasticity is no longer integrated implicitly under integrator='implicit' and 'implicitfast'"
                    .into(),
            );
        }
        let f = &mut m.flexes[fi];
        f.rod = rod;
        if error.is_some() {
            f.error = error;
        }
    }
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

/// `ComputeUnrotatedNodePositions`: the grid's rotation `R0`, measured
/// on the first non-empty cell's edges, and the nodes in that frame.
fn unrotated_nodes(f: &mut Flex, nodexpos: &[V3]) -> ([f64; 9], Vec<V3>) {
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
            let dot = r0[3 * a] * r0[3 * b]
                + r0[3 * a + 1] * r0[3 * b + 1]
                + r0[3 * a + 2] * r0[3 * b + 2];
            let expected = if a == b { 1.0 } else { 0.0 };
            if (dot - expected).abs() > 1e-8 {
                f.error = Some(format!(
                    "flex {:?}: flex grid rotation R0 is not orthonormal",
                    f.name
                ));
            }
        }
    }
    let local = nodexpos.iter().map(|p| mulvecmat(&r0, *p)).collect();
    (r0, local)
}

/// `mjuu_mulvecmat`: each row dotted with the point.
fn mulvecmat(r0: &[f64; 9], p: V3) -> V3 {
    [
        r0[0] * p[0] + r0[1] * p[1] + r0[2] * p[2],
        r0[3] * p[0] + r0[4] * p[1] + r0[5] * p[2],
        r0[6] * p[0] + r0[7] * p[1] + r0[8] * p[2],
    ]
}

/// An interpolated flex's rest data (`mjCFlex::Compile`): `R0` from the
/// first non-empty cell's edges, every node and vertex in that frame, the
/// vertices' coordinates in the nodes' box, and each cell's linear
/// stiffness (`ComputeLinearStiffness`).
fn interp_rest(f: &mut Flex, nodexpos: &[V3], vertxpos: &[V3]) {
    let order = f.order;
    let [cx, cy, cz] = f.cellnum;
    let (ny, nz) = (cy * order + 1, cz * order + 1);
    let g = |i: usize, j: usize, k: usize| i * ny * nz + j * nz + k;
    let (r0, node0) = unrotated_nodes(f, nodexpos);
    let local = |p: V3| mulvecmat(&r0, p);
    f.node0 = node0;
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
    f.vertcell = if f.shell {
        Vec::new()
    } else {
        f.vert0
            .iter()
            .map(|c| active_cell(*c, f.cellnum, &f.cell_empty))
            .collect()
    };
    let ex = f.exact.clone();
    f.cell_stiffness.clear();
    // A strain equality wants the stiffness's modes (of `E = 10`,
    // `nu = 0.3`: geometry only), not the stiffness.
    let strain = f.edge_equality == 3;
    let (ky, kp) = if strain {
        (1e1, 0.3)
    } else {
        (ex.young, ex.poisson)
    };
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
            f.shell_bending = shell_bending(
                &f.node0,
                order,
                f.cellnum,
                ex.young,
                ex.poisson,
                ex.thickness,
            );
        }
        return;
    }
    if ex.young > 0.0 || strain {
        let npe = (order + 1).pow(3);
        // (every full cell takes the first one's matrix, as MuJoCo's loop does)
        let mut k_full_cell: Option<Vec<f64>> = None;
        let mut out_full_cell: Option<Vec<f64>> = None;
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
            let alphas = f.cell_alphas.get(fe).filter(|a| !a.is_empty());
            let k = match alphas {
                None => k_full_cell
                    .get_or_insert_with(|| linear_stiffness(&pos, ky, kp, order, None))
                    .clone(),
                Some(a) => linear_stiffness(&pos, ky, kp, order, Some(a)),
            };
            f.cell_stiffness.push(if !strain {
                k
            } else if alphas.is_none() {
                out_full_cell
                    .get_or_insert_with(|| eigen_modes(&k, 3 * npe))
                    .clone()
            } else {
                eigen_modes(&k, 3 * npe)
            });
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
                let t =
                    (if tau >= 0.0 { 1.0 } else { -1.0 }) / (tau.abs() + (1.0 + tau * tau).sqrt());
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
                out.push(
                    (c[0] * order + li) * ny * nz + (c[1] * order + lj) * nz + c[2] * order + lk,
                );
            }
        }
    }
    out
}

/// A strain equality's rows (`mjEQ_FLEXSTRAIN`): the element's nodes
/// turned into its corotated frame, each stored mode's dot with their
/// displacement from rest, its Jacobian, and the element's dofs.
pub fn strain_rows(
    m: &Model,
    d: &Data,
    fi: usize,
    data: &[f64],
) -> Vec<(f64, Vec<f64>, Vec<usize>)> {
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
        // the corotation, each column of the gradient over the cell's rest extent
        let q = cell_rotation(order, &xc, cell_dref(f, c[0], c[1], c[2]));
        let [_, cy, cz] = f.cellnum;
        (g, q, c[0] * cy * cz + c[1] * cz + c[2])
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
fn linear_stiffness_2d(
    pos: &[V3],
    e: f64,
    nu: f64,
    order: usize,
    thickness: f64,
    normal: usize,
) -> Vec<f64> {
    let nb = order + 1;
    let npe = nb * nb;
    let ndof = 3 * npe;
    let mut k = vec![0.0; ndof * ndof];
    let (a0, a1) = ((normal + 1) % 3, (normal + 2) % 3);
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
                    grad.push([
                        dphi(s, b0, order) * phi(t, b1, order),
                        phi(s, b0, order) * dphi(t, b1, order),
                    ]);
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
fn shell_bending(
    node0: &[V3],
    order: usize,
    cellnum: [usize; 3],
    young: f64,
    poisson: f64,
    thickness: f64,
) -> Vec<f64> {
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
    let neighbor = |fid: usize,
                    q0: usize,
                    q1: usize,
                    dir: usize,
                    side: i64|
     -> (usize, usize, [f64; 2], [f64; 2]) {
        let nax = fid / 2;
        let sign_f = fid % 2;
        let (a0, a1) = ((nax + 1) % 3, (nax + 2) % 3);
        let nc1 = count1[fid];
        let la = [
            if dir == 0 {
                if side > 0 {
                    1.0
                } else {
                    0.0
                }
            } else {
                0.5
            },
            if dir == 1 {
                if side > 0 {
                    1.0
                } else {
                    0.0
                }
            } else {
                0.5
            },
        ];
        let qnb = (if dir == 0 { q0 } else { q1 }) as i64 + side;
        let qmax = if dir == 0 { count0[fid] } else { nc1 } as i64;
        if qnb >= 0 && qnb < qmax {
            let (q0b, q1b) = if dir == 0 {
                (qnb as usize, q1)
            } else {
                (q0, qnb as usize)
            };
            let lb = [
                if dir == 0 {
                    if side > 0 {
                        0.0
                    } else {
                        1.0
                    }
                } else {
                    0.5
                },
                if dir == 1 {
                    if side > 0 {
                        0.0
                    } else {
                        1.0
                    }
                } else {
                    0.5
                },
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
        let xa: Vec<V3> = face_nodes(order, cellnum, ed.fa)
            .0
            .iter()
            .map(|&k| node0[k])
            .collect();
        let xb: Vec<V3> = face_nodes(order, cellnum, ed.fb)
            .0
            .iter()
            .map(|&k| node0[k])
            .collect();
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
        o.copy_from_slice(&[
            ed.fa as f64,
            ed.fb as f64,
            ed.la[0],
            ed.la[1],
            ed.lb[0],
            ed.lb[1],
            k,
            dn0[0],
            dn0[1],
            dn0[2],
        ]);
    }
    out
}

/// The compiler's face tangents and normal (`mjuu_crossvec`).
fn face_frame_uu(order: usize, x: &[V3], local: [f64; 2]) -> (V3, V3, V3) {
    face_frame(order, x, local)
}

/// `ComputeLinearStiffness`: a cell's small-strain stiffness by Gauss
/// quadrature, as the compiler sums it.
fn linear_stiffness(
    pos: &[V3],
    e: f64,
    nu: f64,
    order: usize,
    alphas: Option<&Vec<f64>>,
) -> Vec<f64> {
    let nb = order + 1;
    let n = nb * nb * nb;
    let ndof = 3 * n;
    let mut k = vec![0.0; ndof * ndof];
    let dx = pos[n - 1][0] - pos[0][0];
    let dy = pos[n - 1][1] - pos[0][1];
    let dz = pos[n - 1][2] - pos[0][2];
    let det_j = dx * dy * dz;
    let inv_j = [1.0 / dx, 1.0 / dy, 1.0 / dz];
    let la = e * nu / (1.0 + nu) / (1.0 - 2.0 * nu);
    let mu = e / (2.0 * (1.0 + nu));
    type M = [[f64; 3]; 3];
    // A cut cell: the composite rule with the FCM multipliers, the
    // gradients' outer products summed first.
    if let Some(alphas) = alphas.filter(|a| !a.is_empty()) {
        let nq_axis = super::flex_fcm::FCM_SUBDIV * nb;
        let (points, weight) = super::flex_fcm::composite_gauss_legendre(order);
        let mut phi_tab = vec![0.0; nb * nq_axis];
        let mut dphi_tab = vec![0.0; nb * nq_axis];
        for b in 0..nb {
            for p in 0..nq_axis {
                phi_tab[b * nq_axis + p] = phi(points[p], b, order);
                dphi_tab[b * nq_axis + p] = dphi(points[p], b, order);
            }
        }
        let mut g: Vec<M> = vec![[[0.0; 3]; 3]; n * n];
        let mut grad = vec![[0.0; 3]; n];
        let mut q_idx = 0;
        for ps in 0..nq_axis {
            for pt in 0..nq_axis {
                for pu in 0..nq_axis {
                    let alpha = alphas[q_idx];
                    q_idx += 1;
                    let dvol = weight[ps] * weight[pt] * weight[pu] * det_j * alpha;
                    let mut dof = 0;
                    for bx in 0..nb {
                        let ph_s = phi_tab[bx * nq_axis + ps];
                        let dph_s = inv_j[0] * dphi_tab[bx * nq_axis + ps];
                        for by in 0..nb {
                            let ph_t = phi_tab[by * nq_axis + pt];
                            let dph_t = inv_j[1] * dphi_tab[by * nq_axis + pt];
                            let st_x = dph_s * ph_t;
                            let st_y = ph_s * dph_t;
                            let st_z = ph_s * ph_t * inv_j[2];
                            for bz in 0..nb {
                                let ph_u = phi_tab[bz * nq_axis + pu];
                                let dph_u = dphi_tab[bz * nq_axis + pu];
                                grad[dof] = [st_x * ph_u, st_y * ph_u, st_z * dph_u];
                                dof += 1;
                            }
                        }
                    }
                    for i in 0..n {
                        let f0 = dvol * grad[i][0];
                        let f1 = dvol * grad[i][1];
                        let f2 = dvol * grad[i][2];
                        for j in i..n {
                            let gij = &mut g[i * n + j];
                            gij[0][0] += f0 * grad[j][0];
                            gij[0][1] += f0 * grad[j][1];
                            gij[0][2] += f0 * grad[j][2];
                            gij[1][0] += f1 * grad[j][0];
                            gij[1][1] += f1 * grad[j][1];
                            gij[1][2] += f1 * grad[j][2];
                            gij[2][0] += f2 * grad[j][0];
                            gij[2][1] += f2 * grad[j][1];
                            gij[2][2] += f2 * grad[j][2];
                        }
                    }
                }
            }
        }
        for i in 0..n {
            for j in i + 1..n {
                let gij = g[i * n + j];
                for a in 0..3 {
                    for b in 0..3 {
                        g[j * n + i][a][b] = gij[b][a];
                    }
                }
            }
        }
        for i in 0..n {
            for j in 0..n {
                let gij = &g[i * n + j];
                let dot_g = mu * (gij[0][0] + gij[1][1] + gij[2][2]);
                for kk in 0..3 {
                    for l in 0..3 {
                        let val =
                            la * gij[kk][l] + mu * gij[l][kk] + if kk == l { dot_g } else { 0.0 };
                        k[ndof * (3 * i + kk) + 3 * j + l] -= val;
                    }
                }
            }
        }
        return k;
    }
    // A full cell: `quadratureGaussLegendre` on [0, 1].
    let mut points = vec![0.0; nb];
    let mut weight = vec![0.0; nb];
    super::flex_fcm::gauss_legendre(&mut points, &mut weight, nb, 0.0, 1.0);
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
                                k[at] -= 2.0 * mu * trace(&inner(&sym(&du), &sym(&dv))) * dvol;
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

/// The nodes' world positions and velocities (`mju_flexGatherState`; a
/// shell's cage has no interior nodes).
pub fn node_state(m: &Model, d: &Data, fi: usize, vel: bool) -> (Vec<V3>, Vec<V3>) {
    let f = &m.flexes[fi];
    let x = node_xpos(m, d, fi);
    let v: Vec<V3> = if vel {
        (0..x.len())
            .map(|i| {
                let b = f.nodebody[i];
                let o = super::sensor::object_velocity(m, d, Obj::Body(b), false);
                add(
                    [o[3], o[4], o[5]],
                    cross([o[0], o[1], o[2]], sub(x[i], d.xipos[b])),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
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

/// `mju_flexActiveCell`: a point's (clamped) natural cell if it is not
/// empty, otherwise the nearest non-empty cell (distance to the cell's
/// box in cell units, the first minimum in cell order).
pub fn active_cell(coord: V3, cellnum: [usize; 3], cellempty: &[bool]) -> usize {
    let [cx, cy, cz] = cellnum;
    if cx == 1 && cy == 1 && cz == 1 {
        return 0;
    }
    let nat = |k: usize| {
        ((coord[k] * cellnum[k] as f64).floor() as i64)
            .min(cellnum[k] as i64 - 1)
            .max(0) as usize
    };
    let mut cell = nat(0) * cy * cz + nat(1) * cz + nat(2);
    if cellempty.is_empty() || !cellempty[cell] {
        return cell;
    }
    let u = [
        coord[0] * cx as f64,
        coord[1] * cy as f64,
        coord[2] * cz as f64,
    ];
    // `mju_clip`
    let clip = |x: f64, lo: f64, hi: f64| f64::max(lo, f64::min(hi, x));
    let mut best = 1e10;
    for i in 0..cx {
        let dx = u[0] - clip(u[0], i as f64, (i + 1) as f64);
        for j in 0..cy {
            let dy = u[1] - clip(u[1], j as f64, (j + 1) as f64);
            for k in 0..cz {
                let c = i * cy * cz + j * cz + k;
                if cellempty[c] {
                    continue;
                }
                let dz = u[2] - clip(u[2], k as f64, (k + 1) as f64);
                let dist2 = dx * dx + dy * dy + dz * dz;
                if dist2 < best {
                    best = dist2;
                    cell = c;
                }
            }
        }
    }
    cell
}

/// `mju_cellLookup`: a point's cell-local coordinates and its cell's
/// nodes; in `cell`, when that is given and is not the point's natural
/// cell, the coordinates extrapolated within [-0.02, 1.02]
/// (`mju_flexCellLocal`).
pub fn cell_lookup(
    coord: V3,
    cellnum: [usize; 3],
    order: usize,
    cell: Option<usize>,
) -> (V3, Vec<usize>) {
    let mut c = [0usize; 3];
    let mut local = [0.0; 3];
    for k in 0..3 {
        let n = cellnum[k] as i64;
        c[k] = ((coord[k] * n as f64).floor() as i64).min(n - 1).max(0) as usize;
    }
    // `mju_flexClip`
    let clip = |x: f64, lo: f64, hi: f64| {
        if x < lo {
            lo
        } else if x > hi {
            hi
        } else {
            x
        }
    };
    let [_, cy, cz] = cellnum;
    match cell {
        Some(cell) if cell != c[0] * cy * cz + c[1] * cz + c[2] => {
            c = [cell / (cy * cz), (cell / cz) % cy, cell % cz];
            const MAX_EXTRAP: f64 = 0.02;
            for k in 0..3 {
                local[k] = clip(
                    coord[k] * cellnum[k] as f64 - c[k] as f64,
                    -MAX_EXTRAP,
                    1.0 + MAX_EXTRAP,
                );
            }
        }
        _ => {
            for k in 0..3 {
                local[k] = clip(coord[k] * cellnum[k] as f64 - c[k] as f64, 0.0, 1.0);
            }
        }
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

/// A vertex's `flex_vertcell` (its active cell where the model carries none).
fn vertcell_of(f: &Flex, v: usize, coord: V3) -> usize {
    match f.vertcell.get(v) {
        Some(&c) => c,
        None => active_cell(coord, f.cellnum, &f.cell_empty),
    }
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
    // A shell's cage (`mj_contactBodyWeight`, shell cage mode): each
    // vertex's four cage weights (`mj_flexVertWeights`: zeros left out, a
    // node met twice summed) scaled by the vertex's own.
    if let Some(cage) = &f.cage {
        let mut out: Vec<(usize, f64)> = Vec::new();
        for &(v, vw) in verts {
            let (ni, wi) = (&cage.vertnode[v], &cage.vertweight[v]);
            let mut nodes: Vec<(usize, f64)> = Vec::with_capacity(4);
            for k in 0..4 {
                if wi[k] == 0.0 {
                    continue;
                }
                if let Some(e) = nodes.iter_mut().find(|e| e.0 == ni[k]) {
                    e.1 += wi[k];
                } else {
                    nodes.push((ni[k], wi[k]));
                }
            }
            for (n, nw) in nodes {
                let wq = vw * nw;
                if wq == 0.0 {
                    continue;
                }
                if let Some(e) = out.iter_mut().find(|e| e.0 == f.nodebody[n]) {
                    e.1 += wq;
                } else {
                    out.push((f.nodebody[n], wq));
                }
            }
        }
        return out;
    }
    let mut coord = [0.0; 3];
    for &(v, w) in verts {
        coord = add_scl(coord, f.vert0[v], w.abs());
    }
    // Volume mode (`mj_contactBodyWeight`): one vertex in its own cell;
    // a blend clipped to the box of its vertices, in its active cell;
    // every node of the cell with a weight that is not zero.
    if !f.shell {
        let cell = if verts.len() == 1 {
            coord = f.vert0[verts[0].0];
            vertcell_of(f, verts[0].0, coord)
        } else {
            for k in 0..3 {
                let (mut lo, mut hi) = (f.vert0[verts[0].0][k], f.vert0[verts[0].0][k]);
                for &(v, _) in &verts[1..] {
                    lo = f64::min(lo, f.vert0[v][k]);
                    hi = f64::max(hi, f.vert0[v][k]);
                }
                coord[k] = f64::max(lo, f64::min(hi, coord[k]));
            }
            active_cell(coord, f.cellnum, &f.cell_empty)
        };
        let (local, idx) = cell_lookup(coord, f.cellnum, f.order, Some(cell));
        let basis = basis_array(local, f.order);
        let mut out: Vec<(usize, f64)> = Vec::new();
        for (j, &n) in idx.iter().enumerate() {
            if basis[j] == 0.0 {
                continue;
            }
            if let Some(e) = out.iter_mut().find(|e| e.0 == f.nodebody[n]) {
                e.1 += basis[j];
            } else {
                out.push((f.nodebody[n], basis[j]));
            }
        }
        return out;
    }
    let (local, idx) = cell_lookup(coord, f.cellnum, f.order, None);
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
    let (nx, ny, nz) = (
        f.cellnum[0] * o + 1,
        f.cellnum[1] * o + 1,
        f.cellnum[2] * o + 1,
    );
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
                let (s, t, u) = (
                    i as f64 / (nx - 1) as f64,
                    jj as f64 / (ny - 1) as f64,
                    k as f64 / (nz - 1) as f64,
                );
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
    // What the flexcomps left in MuJoCo's FCM cache, in their order.
    let mut fcm_cache = super::flex_fcm::Cache::new();
    for f in &m.flexes {
        fcm_cache.extend(f.fcm_cache.iter().cloned());
    }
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
        // A box-section rod's radius is its minor half-size.
        if dim == 1 && f.order == 0 && !f.rigid && f.exact.young > 0.0 && f.exact.section == 1 {
            f.radius = f64::min(f.exact.sectionsize[0], f.exact.sectionsize[1]);
        }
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
        // (None between particles.)
        for e in 0..if dim == 0 { 0 } else { nelem } {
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
        f.flaps = vec![[-1, -1]; f.edges.len()];
        if dim == 2 {
            let mut seen = vec![false; f.edges.len()];
            for e in 0..nelem {
                let v = &f.elem[3 * e..3 * e + 3];
                for (k, le) in ELEDGE[1].iter().enumerate() {
                    let id = f.elemedge[3 * e + k];
                    let opposite = v[(le[1] + 1) % 3] as i64;
                    if !seen[id] {
                        seen[id] = true;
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
        let (elemlayer, evpair, shell_tri) = shell_pairs(&f.elem, dim, nelem);
        f.shell_tri = shell_tri;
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
        // Interpolated (volume): the grid's own frame (`ComputeUnrotatedNodePositions`),
        // the vertices' coordinates in its box, each cell's stiffness.
        if f.order > 0 && !f.shell {
            // A raw flex's empty cells come from its vertices
            // (`ComputeCellEmpty`, volume mode only).
            // The empty cells and the FCM quadrature come from the vertices
            // again (`ComputeCellEmpty`, volume mode only): the vertices in
            // the frame of the grid, the cells dividing the box of the nodes.
            let [cx, cy, cz] = f.cellnum;
            if !f.shell && cx * cy * cz >= 1 {
                let (r0, node_local) = unrotated_nodes(f, &nodexpos);
                let vert_local: Vec<V3> = pos.iter().map(|p| mulvecmat(&r0, *p)).collect();
                let mut minmax = [1e10, 1e10, 1e10, -1e10, -1e10, -1e10];
                for p in &node_local {
                    for k in 0..3 {
                        minmax[k] = f64::min(minmax[k], p[k]);
                        minmax[k + 3] = f64::max(minmax[k + 3], p[k]);
                    }
                }
                let fcm = super::flex_fcm::cached(
                    &mut fcm_cache,
                    &vert_local,
                    &f.elem,
                    dim,
                    &minmax,
                    f.cellnum,
                    f.order,
                );
                f.cell_empty = fcm.empty;
                f.cell_alphas = fcm.alphas;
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
            // Per-element stretching stiffness: 21 numbers a triangle, 24
            // a tetrahedron.
            if dim > 1 {
                f.stiffness = vec![0.0; (if dim == 3 { 24 } else { 21 }) * nelem];
            }
            for t in 0..nelem {
                let v: Vec<usize> = f.elem[(dim + 1) * t..(dim + 1) * (t + 1)].to_vec();
                if dim == 2 && f.elastic2d >= 2 && ex.thickness > 0.0 {
                    let mut shear = None;
                    if ex.shear > 0.0 {
                        let uv = [0, 1, 2].map(|i| ex.texcoord[ex.elemtexcoord[3 * t + i]]);
                        let Some((d1, d2)) = material_frame([0, 1, 2].map(|i| pos[v[i]]), uv)
                        else {
                            f.error = Some(format!(
                                "flex {:?}: degenerate triangle or texcoord in element {t}, cannot define the \
                                 material axes",
                                f.name
                            ));
                            break;
                        };
                        shear = Some((ex.shear, d1, d2));
                    }
                    stiffness_2d(
                        &mut f.stiffness,
                        &pos,
                        &v,
                        t,
                        ex.young,
                        ex.poisson,
                        ex.thickness,
                        shear,
                    );
                } else if dim == 3 {
                    stiffness_3d(&mut f.stiffness, &pos, &v, t, ex.young, ex.poisson);
                }
            }
            // Cloth bending (`ComputeShellBending`), from the plate's
            // bending rigidity.
            if dim == 2 && (f.elastic2d == 1 || f.elastic2d == 3) {
                let rigidity = ex.young * ex.thickness * ex.thickness * ex.thickness
                    / (12.0 * (1.0 - ex.poisson * ex.poisson));
                let flaps: Vec<[i64; 4]> = (0..f.edges.len())
                    .map(|e| {
                        [
                            f.edges[e][0] as i64,
                            f.edges[e][1] as i64,
                            f.flaps[e][0],
                            f.flaps[e][1],
                        ]
                    })
                    .collect();
                f.bending = cr1_bending(&pos, &f.elem, &f.elemedge, &flaps, rigidity, ex.poisson);
                // The thickness goes in a number the stretch metric leaves.
                if ex.stressyield[1] > 0.0 && !f.stiffness.is_empty() {
                    f.stiffness[6] = ex.thickness;
                }
            }
        }
        // A shell's cage, its elasticity and the vertices' binding.
        if f.shell && f.order == 1 && f.error.is_none() {
            cage_rest(f, &nodexpos, &pos);
        }
    }
}

/// An interpolated shell (`mjCFlex::Compile`, shell mode): the box's
/// surface quads over the wrapped nodes split into the cage's triangles
/// (`TriangulateCage`); those stretch as a cloth's elements do (21 numbers
/// each, a degenerate triangle none) and bend across their edges
/// (`ComputeShellBending` on the cage); every vertex bound to four nodes
/// (`BindVerticesToCage`). The nodes rest where they are (`flex_node0`).
fn cage_rest(f: &mut Flex, nodexpos: &[V3], vertxpos: &[V3]) {
    let ex = f.exact.clone();
    let [cx, cy, cz] = f.cellnum;
    f.node0 = nodexpos.to_vec();
    f.cell_stiffness.clear();
    let (_, quads) = super::flex_cage::box_surface_quads(cx + 1, cy + 1, cz + 1);
    let mut cage = super::flex_cage::triangulate(f.cellnum, nodexpos, &quads);
    let nctri = cage.elem.len() / 3;
    f.stiffness.clear();
    f.bending.clear();
    if ex.young > 0.0 && ex.thickness > 0.0 {
        if f.elastic2d & 2 != 0 {
            f.stiffness = vec![0.0; 21 * nctri];
            for t in 0..nctri {
                let v = &cage.elem[3 * t..3 * t + 3];
                if volume_2d(nodexpos, v).abs() <= MINVAL {
                    continue;
                }
                let shear = if ex.shear > 0.0 {
                    quad_frame(nodexpos, &quads[t / 2])
                } else {
                    None
                };
                let shear = shear.map(|(d1, d2)| (ex.shear, d1, d2));
                stiffness_2d(
                    &mut f.stiffness,
                    nodexpos,
                    v,
                    t,
                    ex.young,
                    ex.poisson,
                    ex.thickness,
                    shear,
                );
                if f.stiffness[21 * t..21 * (t + 1)]
                    .iter()
                    .any(|k| !k.is_finite())
                {
                    f.stiffness[21 * t..21 * (t + 1)].fill(0.0);
                }
            }
        }
        if f.elastic2d & 1 != 0 {
            let rigidity = ex.young * ex.thickness * ex.thickness * ex.thickness
                / (12.0 * (1.0 - ex.poisson * ex.poisson));
            let flaps: Vec<[i64; 4]> = (0..cage.edges.len())
                .map(|e| {
                    [
                        cage.edges[e][0] as i64,
                        cage.edges[e][1] as i64,
                        cage.flaps[e][0],
                        cage.flaps[e][1],
                    ]
                })
                .collect();
            f.bending = cr1_bending(
                nodexpos,
                &cage.elem,
                &cage.elemedge,
                &flaps,
                rigidity,
                ex.poisson,
            );
            if ex.stressyield[1] > 0.0 {
                if f.stiffness.is_empty() {
                    f.stiffness = vec![0.0; 21 * nctri];
                }
                f.stiffness[6] = ex.thickness;
            }
        }
    }
    let (vertnode, vertweight, vertcell) =
        super::flex_cage::bind_vertices(vertxpos, nodexpos, &cage.elem);
    cage.vertnode = vertnode;
    cage.vertweight = vertweight;
    f.vertcell = vertcell;
    // (mj_flexCageEdgeLen0)
    cage.len0 = cage
        .edges
        .iter()
        .map(|e| {
            let dif = sub(nodexpos[e[0]], nodexpos[e[1]]);
            (dif[0] * dif[0] + dif[1] * dif[1] + dif[2] * dif[2]).sqrt()
        })
        .collect();
    f.cage = Some(cage);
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

/// `flexPointMap`, gathering: a generalized vector at a world point on
/// `body` (`J_p·vec`). A body of slides alone takes its axes from cdof;
/// any other walks the dofs moving it, as `mj_jac` does.
fn point_gather(m: &Model, d: &Data, body: usize, point: V3, vec: &[f64]) -> V3 {
    let w = m.bodies[body].weldid;
    let wb = &m.bodies[w];
    let mut res = [0.0; 3];
    if wb.dofnum == 0 {
        return res;
    }
    let da = wb.dofadr;
    if m.body_simple[w] == 2 {
        for j in 0..wb.dofnum {
            let c = &d.cdof[da + j];
            for k in 0..3 {
                res[k] += c[3 + k] * vec[da + j];
            }
        }
        return res;
    }
    let offset = sub(point, d.subtree_com[wb.rootid]);
    let mut i = Some(da + wb.dofnum - 1);
    while let Some(k) = i {
        let c = &d.cdof[k];
        let mut column = cross([c[0], c[1], c[2]], offset);
        column[0] += c[3];
        column[1] += c[4];
        column[2] += c[5];
        for x in 0..3 {
            res[x] += column[x] * vec[k];
        }
        i = m.dofs[k].parent;
    }
    res
}

/// `flexPointMap`, scattering: a world force at a point on `body` added
/// to generalized forces (`res += scale·J_pᵀ·vec`).
fn point_scatter(
    m: &Model,
    d: &Data,
    body: usize,
    point: V3,
    res: &mut [f64],
    vec: V3,
    scale: f64,
) {
    let w = m.bodies[body].weldid;
    let wb = &m.bodies[w];
    if wb.dofnum == 0 {
        return;
    }
    let da = wb.dofadr;
    if m.body_simple[w] == 2 {
        for j in 0..wb.dofnum {
            let c = &d.cdof[da + j];
            res[da + j] += scale * dot([c[3], c[4], c[5]], vec);
        }
        return;
    }
    let offset = sub(point, d.subtree_com[wb.rootid]);
    let mut i = Some(da + wb.dofnum - 1);
    while let Some(k) = i {
        let c = &d.cdof[k];
        let mut column = cross([c[0], c[1], c[2]], offset);
        column[0] += c[3];
        column[1] += c[4];
        column[2] += c[5];
        res[k] += scale * dot(column, vec);
        i = m.dofs[k].parent;
    }
}

/// `mj_flexGather` for a flex that is not interpolated: a generalized
/// vector (qvel, say) at each vertex, in world coordinates.
pub fn gather(m: &Model, d: &Data, fi: usize, vec: &[f64]) -> Vec<V3> {
    let f = &m.flexes[fi];
    (0..d.flexvert_xpos[fi].len())
        .map(|v| point_gather(m, d, f.vertbody[v], d.flexvert_xpos[fi][v], vec))
        .collect()
}

/// `mj_flexScatter` for a flex that is not interpolated: world forces on
/// the vertices added to generalized forces, pin reactions included.
pub fn scatter(m: &Model, d: &Data, fi: usize, res: &mut [f64], vec: &[V3], scale: f64) {
    let f = &m.flexes[fi];
    for (v, frc) in vec.iter().enumerate() {
        point_scatter(
            m,
            d,
            f.vertbody[v],
            d.flexvert_xpos[fi][v],
            res,
            *frc,
            scale,
        );
    }
}

/// `mj_flexNodeGather`: a generalized vector at each node, in world
/// coordinates.
pub(super) fn node_gather(m: &Model, d: &Data, fi: usize, nodes: &[V3], vec: &[f64]) -> Vec<V3> {
    let f = &m.flexes[fi];
    (0..nodes.len())
        .map(|i| point_gather(m, d, f.nodebody[i], nodes[i], vec))
        .collect()
}

/// `mj_flexNodeScatter`: world forces on the nodes added to generalized
/// forces.
fn node_scatter(
    m: &Model,
    d: &Data,
    fi: usize,
    nodes: &[V3],
    res: &mut [f64],
    vec: &[V3],
    scale: f64,
) {
    let f = &m.flexes[fi];
    for (i, frc) in vec.iter().enumerate() {
        if frc[0] == 0.0 && frc[1] == 0.0 && frc[2] == 0.0 {
            continue;
        }
        point_scatter(m, d, f.nodebody[i], nodes[i], res, *frc, scale);
    }
}

/// `mj_wrapAngle`: an angle brought into [-pi, pi].
pub(super) fn wrap_angle(a: f64) -> f64 {
    let pi = std::f64::consts::PI;
    if a > pi || a < -pi {
        a - 2.0 * pi * ((a + pi) / (2.0 * pi)).floor()
    } else {
        a
    }
}

/// `mj_dihedralAngleGrad`: the signed dihedral angle between triangles
/// (x0, x1, x2) and (x1, x0, x3) across their edge (x0, x1), when asked
/// for, and its gradient by the four points; nearly collapsed flaps are
/// held to an altitude a thousandth of the edge. None when degenerate.
pub fn dihedral_angle_grad(x0: V3, x1: V3, x2: V3, x3: V3, theta: bool) -> Option<(f64, [V3; 4])> {
    let e0 = sub(x1, x0);
    let e1 = sub(x2, x0);
    let e2 = sub(x3, x0);
    let e3 = sub(x2, x1);
    let e4 = sub(x3, x1);
    let n1 = cross(e0, e1);
    let n2 = cross(e2, e0);
    let l2 = dot(e0, e0);
    let n1_sq = dot(n1, n1);
    let n2_sq = dot(n2, n2);
    if l2 <= MINVAL * MINVAL || n1_sq <= MINVAL * MINVAL || n2_sq <= MINVAL * MINVAL {
        return None;
    }
    let l = l2.sqrt();
    let mut th = 0.0;
    if theta {
        let n1xn2 = cross(n1, n2);
        let s = dot(n1xn2, e0) / l;
        let c = dot(n1, n2);
        th = s.atan2(c);
    }
    let floor = 1e-6 * l2 * l2;
    let (inv1, inv2);
    if n1_sq < floor && n1_sq <= n2_sq {
        inv1 = 1.0 / (l * floor);
        inv2 = (n1_sq / n2_sq) / (l * floor);
    } else if n2_sq < floor {
        inv1 = (n2_sq / n1_sq) / (l * floor);
        inv2 = 1.0 / (l * floor);
    } else {
        inv1 = 1.0 / (l * n1_sq);
        inv2 = 1.0 / (l * n2_sq);
    }
    let u1 = scl(n1, inv1);
    let u2 = scl(n2, inv2);
    let c01 = -dot(e0, e3);
    let c02 = -dot(e0, e4);
    let c11 = dot(e0, e1);
    let c12 = dot(e0, e2);
    let mut grad = [[0.0; 3]; 4];
    for j in 0..3 {
        grad[0][j] = c01 * u1[j] + c02 * u2[j];
        grad[1][j] = c11 * u1[j] + c12 * u2[j];
        grad[2][j] = -l2 * u1[j];
        grad[3][j] = -l2 * u2[j];
    }
    Some((th, grad))
}

/// `mj_flexPassiveBend`: a cloth's bending, area-weighted Crouzeix-Raviart
/// on the dihedral angles: each interior edge's angle (less its rest
/// value) and rate, each triangle's 3×3 matrix turning its edges' angles
/// into torques, each torque spread over the edge's four vertices by the
/// angle's gradient.
fn passive_bend(m: &Model, d: &mut Data, fi: usize, spring: bool, damper: bool) {
    let f = &m.flexes[fi];
    let cage = f.cage.as_ref();
    if (cage.is_none() && f.dim != 2) || f.bending.is_empty() {
        return;
    }
    let damp = if damper { f.damping } else { 0.0 };
    let damper = damp != 0.0;
    if !spring && !damper {
        return;
    }
    // A shell's cage stands in for the mesh: its nodes, edges, flaps and
    // triangles.
    let node_pos = if cage.is_some() {
        node_xpos(m, d, fi)
    } else {
        Vec::new()
    };
    let (xpos, fedges, fflaps, felem, felemedge): (
        &[V3],
        &[[usize; 2]],
        &[[i64; 2]],
        &[usize],
        &[usize],
    ) = match cage {
        Some(c) => (&node_pos, &c.edges, &c.flaps, &c.elem, &c.elemedge),
        None => (
            &d.flexvert_xpos[fi],
            &f.edges,
            &f.flaps,
            &f.elem,
            &f.elemedge,
        ),
    };
    let nvert = xpos.len();
    let nedge = fedges.len();
    let nelem = felem.len() / 3;
    let b = &f.bending;
    let mbase = &b[nedge..];
    let yielded = super::flex_plastic::bend_state(f, d, fi);
    let vvel = if !damper {
        Vec::new()
    } else if cage.is_some() {
        node_gather(m, d, fi, &node_pos, &d.qvel)
    } else {
        gather(m, d, fi, &d.qvel)
    };
    let mut sp = vec![[0.0; 3]; nvert];
    let mut dp = vec![[0.0; 3]; nvert];
    let mut dtheta = vec![0.0; nedge];
    let mut dtheta_dot = vec![0.0; nedge];
    let mut tau_spring = vec![0.0; nedge];
    let mut tau_damp = vec![0.0; nedge];
    let mut grads = vec![[[0.0; 3]; 4]; nedge];
    let mut valid = vec![false; nedge];
    // Angles, rates and gradients per interior edge.
    for e in 0..nedge {
        let fl = fflaps[e];
        if fl[1] == -1 {
            continue;
        }
        let v = [fedges[e][0], fedges[e][1], fl[0] as usize, fl[1] as usize];
        let Some((theta, grad)) =
            dihedral_angle_grad(xpos[v[0]], xpos[v[1]], xpos[v[2]], xpos[v[3]], spring)
        else {
            continue;
        };
        valid[e] = true;
        grads[e] = grad;
        if spring {
            let rest = b[e] + yielded.map_or(0.0, |p| p[e]);
            dtheta[e] = wrap_angle(theta - rest);
        }
        if damper {
            let mut rate = 0.0;
            for i in 0..4 {
                rate += dot(grad[i], vvel[v[i]]);
            }
            dtheta_dot[e] = rate;
        }
    }
    // Edge torques, triangle by triangle.
    for t in 0..nelem {
        let mt = &mbase[SHELL_BEND_SIZE * t..SHELL_BEND_SIZE * t + 6];
        let (e0, e1, e2) = (felemedge[3 * t], felemedge[3 * t + 1], felemedge[3 * t + 2]);
        if spring {
            let (q0, q1, q2) = (dtheta[e0], dtheta[e1], dtheta[e2]);
            tau_spring[e0] += mt[0] * q0 + mt[1] * q1 + mt[2] * q2;
            tau_spring[e1] += mt[1] * q0 + mt[3] * q1 + mt[4] * q2;
            tau_spring[e2] += mt[2] * q0 + mt[4] * q1 + mt[5] * q2;
        }
        if damper {
            let (r0, r1, r2) = (dtheta_dot[e0], dtheta_dot[e1], dtheta_dot[e2]);
            tau_damp[e0] += mt[0] * r0 + mt[1] * r1 + mt[2] * r2;
            tau_damp[e1] += mt[1] * r0 + mt[3] * r1 + mt[4] * r2;
            tau_damp[e2] += mt[2] * r0 + mt[4] * r1 + mt[5] * r2;
        }
    }
    // Torques onto the four flap vertices.
    for e in 0..nedge {
        if !valid[e] {
            continue;
        }
        let fl = fflaps[e];
        let v = [fedges[e][0], fedges[e][1], fl[0] as usize, fl[1] as usize];
        let g = &grads[e];
        if spring && tau_spring[e] != 0.0 {
            for i in 0..4 {
                for x in 0..3 {
                    sp[v[i]][x] += g[i][x] * tau_spring[e];
                }
            }
        }
        if damper && tau_damp[e] != 0.0 {
            for i in 0..4 {
                for x in 0..3 {
                    dp[v[i]][x] += g[i][x] * tau_damp[e];
                }
            }
        }
    }
    if spring {
        let mut out = std::mem::take(&mut d.qfrc_spring);
        if cage.is_some() {
            node_scatter(m, d, fi, &node_pos, &mut out, &sp, -1.0);
        } else {
            scatter(m, d, fi, &mut out, &sp, -1.0);
        }
        d.qfrc_spring = out;
    }
    if damper {
        let mut out = std::mem::take(&mut d.qfrc_damper);
        if cage.is_some() {
            node_scatter(m, d, fi, &node_pos, &mut out, &dp, -damp);
        } else {
            scatter(m, d, fi, &mut out, &dp, -damp);
        }
        d.qfrc_damper = out;
    }
}

/// `mj_stretchEdges`: an element's edges by local vertex, in the order
/// the compiler's stiffness takes them.
const STRETCH_EDGES: [[[usize; 2]; 6]; 2] = [
    [[1, 2], [2, 0], [0, 1], [0, 0], [0, 0], [0, 0]],
    [[0, 1], [1, 2], [2, 0], [2, 3], [0, 3], [1, 3]],
];

/// `mj_stretchTension3`, `mj_stretchTension6`: the packed symmetric edge
/// metric times the edges' elongations.
pub(super) fn stretch_tension(p: &[f64], s: &[f64; 6], nedge: usize) -> [f64; 6] {
    let mut t = [0.0; 6];
    if nedge == 3 {
        let (s0, s1, s2) = (s[0], s[1], s[2]);
        t[0] = p[0] * s0 + p[1] * s1 + p[2] * s2;
        t[1] = p[1] * s0 + p[3] * s1 + p[4] * s2;
        t[2] = p[2] * s0 + p[4] * s1 + p[5] * s2;
    } else {
        let (s0, s1, s2, s3, s4, s5) = (s[0], s[1], s[2], s[3], s[4], s[5]);
        t[0] = p[0] * s0 + p[1] * s1 + p[2] * s2 + p[3] * s3 + p[4] * s4 + p[5] * s5;
        t[1] = p[1] * s0 + p[6] * s1 + p[7] * s2 + p[8] * s3 + p[9] * s4 + p[10] * s5;
        t[2] = p[2] * s0 + p[7] * s1 + p[11] * s2 + p[12] * s3 + p[13] * s4 + p[14] * s5;
        t[3] = p[3] * s0 + p[8] * s1 + p[12] * s2 + p[15] * s3 + p[16] * s4 + p[17] * s5;
        t[4] = p[4] * s0 + p[9] * s1 + p[13] * s2 + p[16] * s3 + p[18] * s4 + p[19] * s5;
        t[5] = p[5] * s0 + p[10] * s1 + p[14] * s2 + p[17] * s3 + p[19] * s4 + p[20] * s5;
    }
    t
}

/// `mj_flexPassiveStretch`: stretch forces from the edges' tensions. With
/// `s = L² - L0²` per edge, an element's tensions are its metric times
/// its edges' `s`, each pulling its two vertices along the edge. The
/// damper (generalized Rayleigh, Kharevych et al.) does the same with
/// `L² - Lprev²`, factored as `dL·(2L - dL)`, `dL` the edge's velocity
/// times the timestep, into qfrc_damper.
fn passive_stretch(m: &Model, d: &mut Data, fi: usize, spring: bool, damper: bool) {
    let f = &m.flexes[fi];
    let cage = f.cage.as_ref();
    // (`mj_flexHasStiffness`: the first element's record; on a cage any
    // triangle's)
    let has = match cage {
        Some(_) => f.stiffness.chunks_exact(21).any(|k| k[0] != 0.0),
        None => !f.stiffness.is_empty() && f.stiffness[0] != 0.0,
    };
    if !has {
        return;
    }
    let h = m.opt.timestep;
    let kd = if damper && h > 0.0 {
        f.damping / h
    } else {
        0.0
    };
    if !spring && kd == 0.0 {
        return;
    }
    let dim = if cage.is_some() { 2 } else { f.dim };
    let (nedge, nvert, stride) = if dim == 2 { (3, 3, 21) } else { (6, 4, 24) };
    let edges = &STRETCH_EDGES[dim - 2];
    let k = &f.stiffness;
    let yielded = super::flex_plastic::stretch_state(f, d, fi);
    // A shell's cage stands in for the mesh: its nodes and triangles, its
    // edges' lengths and rates measured here, their rest lengths from
    // `flex_node0`.
    let node_pos = if cage.is_some() {
        node_xpos(m, d, fi)
    } else {
        Vec::new()
    };
    let (mut cage_len, mut cage_vel) = (Vec::new(), Vec::new());
    if let Some(c) = cage {
        let vvel = if kd != 0.0 {
            node_gather(m, d, fi, &node_pos, &d.qvel)
        } else {
            Vec::new()
        };
        for e in &c.edges {
            let (n0, n1) = (e[0], e[1]);
            let dif = sub(node_pos[n1], node_pos[n0]);
            let len = (dif[0] * dif[0] + dif[1] * dif[1] + dif[2] * dif[2]).sqrt();
            cage_len.push(len);
            if kd != 0.0 {
                let dv = sub(vvel[n1], vvel[n0]);
                cage_vel.push(if len > MINVAL {
                    dot(dif, dv) / len
                } else {
                    0.0
                });
            }
        }
    }
    let (xpos, felem, felemedge, deformed, velocity, reference): (
        &[V3],
        &[usize],
        &[usize],
        &[f64],
        &[f64],
        &[f64],
    ) = match cage {
        Some(c) => (
            &node_pos,
            &c.elem,
            &c.elemedge,
            &cage_len,
            &cage_vel,
            &c.len0,
        ),
        None => (
            &d.flexvert_xpos[fi],
            &f.elem,
            &f.elemedge,
            &d.flexedge_length[fi],
            &d.flexedge_velocity[fi],
            &f.edge_length0,
        ),
    };
    let n = deformed.len();
    let mut frc = vec![[0.0; 3]; xpos.len()];
    let mut dmp = vec![[0.0; 3]; xpos.len()];
    // Per edge, once: the squared-length difference and the damper's
    // elongation.
    let snh = f.neo_hookean();
    let mut edge_dsq = vec![0.0; n];
    let mut edge_damp = vec![0.0; n];
    if spring {
        for e in 0..n {
            let (def, r) = (deformed[e], reference[e]);
            edge_dsq[e] = def * def - r * r;
        }
    }
    if kd != 0.0 && !snh {
        for e in 0..n {
            let dl = velocity[e] * h;
            edge_damp[e] = dl * (2.0 * deformed[e] - dl) * kd;
        }
    }
    let force = |out: &mut [V3], vert: &[usize], tension: &[f64; 6], edgevec: &[[f64; 3]; 6]| {
        for e in 0..nedge {
            for i in 0..2 {
                for x in 0..3 {
                    let gradient = if i == 0 {
                        edgevec[e][x]
                    } else {
                        -edgevec[e][x]
                    };
                    out[vert[edges[e][i]]][x] -= tension[e] * gradient;
                }
            }
        }
    };
    for t in 0..felem.len() / (dim + 1) {
        let vert = &felem[(dim + 1) * t..(dim + 1) * t + nvert];
        let te = &felemedge[nedge * t..nedge * (t + 1)];
        let packed = &k[stride * t..stride * (t + 1)];
        let mut edgevec = [[0.0; 3]; 6];
        for e in 0..nedge {
            for x in 0..3 {
                edgevec[e][x] = xpos[vert[edges[e][0]]][x] - xpos[vert[edges[e][1]]][x];
            }
        }
        if spring {
            let mut elongation = [0.0; 6];
            for e in 0..nedge {
                elongation[e] = edge_dsq[te[e]];
                if let Some(p) = yielded {
                    elongation[e] -= p[nedge * t + e];
                }
            }
            let mut tension = stretch_tension(packed, &elongation, nedge);
            if snh {
                super::snh::cubic(&mut tension, &elongation, packed[21]);
                let (ratio, grad) = super::snh::volume(&edgevec, packed);
                let pressure = 2.0 * packed[22] * (ratio - 1.0);
                force(&mut frc, vert, &tension, &edgevec);
                for v in 0..4 {
                    frc[vert[v]] = add_scl(frc[vert[v]], grad[v], -pressure);
                }
            } else {
                force(&mut frc, vert, &tension, &edgevec);
            }
        }
        if kd != 0.0 && !snh {
            let mut elongation = [0.0; 6];
            for e in 0..nedge {
                elongation[e] = edge_damp[te[e]];
            }
            let tension = stretch_tension(packed, &elongation, nedge);
            force(&mut dmp, vert, &tension, &edgevec);
        }
    }
    // A neo-Hookean solid's damper is its projected Hessian's, so it never
    // adds energy.
    if snh && kd != 0.0 {
        let vel = gather(m, d, fi, &d.qvel);
        super::efm_flex::stretch_mul(d, f, fi, &mut dmp, &vel, -f.damping);
    }
    if spring {
        let mut out = std::mem::take(&mut d.qfrc_spring);
        if cage.is_some() {
            node_scatter(m, d, fi, &node_pos, &mut out, &frc, 1.0);
        } else {
            scatter(m, d, fi, &mut out, &frc, 1.0);
        }
        d.qfrc_spring = out;
    }
    if kd != 0.0 {
        let mut out = std::mem::take(&mut d.qfrc_damper);
        if cage.is_some() {
            node_scatter(m, d, fi, &node_pos, &mut out, &dmp, 1.0);
        } else {
            scatter(m, d, fi, &mut out, &dmp, 1.0);
        }
        d.qfrc_damper = out;
    }
}

/// `mju_mat2Rot`: the rotation nearest a matrix, refined from `quat`
/// (Müller et al.'s iteration, with exact Riemannian Newton steps on SO(3)
/// where `tr(S)·I − S` is positive definite).
fn mat2rot(quat: &mut Q4, mat: &[f64; 9]) {
    const ROT_EPS: f64 = 1e-9;
    const MAX_NEWTON_ANGLE: f64 = 1.5;
    const TAYLOR_ANGLE: f64 = 0.2;
    const EIG_EPS: f64 = 1e-9;
    // mat2Rot_mulQuatNorm: q times (r0, r1, r2, r3), normalised.
    fn mul_quat_norm(q: &mut Q4, r0: f64, r1: f64, r2: f64, r3: f64) {
        let n0 = q[0] * r0 - q[1] * r1 - q[2] * r2 - q[3] * r3;
        let n1 = q[0] * r1 + q[1] * r0 + q[2] * r3 - q[3] * r2;
        let n2 = q[0] * r2 - q[1] * r3 + q[2] * r0 + q[3] * r1;
        let n3 = q[0] * r3 + q[1] * r2 - q[2] * r1 + q[3] * r0;
        let inv = 1.0 / (n0 * n0 + n1 * n1 + n2 * n2 + n3 * n3).sqrt();
        *q = [n0 * inv, n1 * inv, n2 * inv, n3 * inv];
    }
    // mat2Rot_solveSPD3: (tr(S)·I − S)·w = g by the adjugate, if positive definite.
    fn solve_spd3(s: &[f64; 6], g: &[f64; 3], eps: f64) -> Option<[f64; 3]> {
        let (h00, h11, h22) = (s[1] + s[2], s[0] + s[2], s[0] + s[1]);
        let (h01, h02, h12) = (-s[3], -s[4], -s[5]);
        let c00 = h11 * h22 - h12 * h12;
        let c01 = h02 * h12 - h01 * h22;
        let c02 = h01 * h12 - h02 * h11;
        let det = h00 * c00 + h01 * c01 + h02 * c02;
        let scale = s[0].abs() + s[1].abs() + s[2].abs() + MINVAL;
        let tol = eps * scale;
        let tol2 = tol * scale;
        let tol3 = tol2 * scale;
        if !(h00 > tol && (h00 * h11 - h01 * h01) > tol2 && det > tol3) {
            return None;
        }
        let c11 = h00 * h22 - h02 * h02;
        let c12 = h01 * h02 - h00 * h12;
        let c22 = h00 * h11 - h01 * h01;
        let inv_det = 1.0 / det;
        Some([
            (c00 * g[0] + c01 * g[1] + c02 * g[2]) * inv_det,
            (c01 * g[0] + c11 * g[1] + c12 * g[2]) * inv_det,
            (c02 * g[0] + c12 * g[1] + c22 * g[2]) * inv_det,
        ])
    }
    let mut q = *quat;
    let m = mat;
    let qn = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if qn < MINVAL {
        q = [1.0, 0.0, 0.0, 0.0];
    } else {
        let inv = 1.0 / qn;
        q = [q[0] * inv, q[1] * inv, q[2] * inv, q[3] * inv];
    }
    for _ in 0..500 {
        // mat2Rot_quat2Mat
        let (q00, q01, q02, q03) = (q[0] * q[0], q[0] * q[1], q[0] * q[2], q[0] * q[3]);
        let (q11, q12, q13) = (q[1] * q[1], q[1] * q[2], q[1] * q[3]);
        let (q22, q23, q33) = (q[2] * q[2], q[2] * q[3], q[3] * q[3]);
        let r = [
            q00 + q11 - q22 - q33,
            2.0 * (q12 - q03),
            2.0 * (q13 + q02),
            2.0 * (q12 + q03),
            q00 - q11 + q22 - q33,
            2.0 * (q23 - q01),
            2.0 * (q13 - q02),
            2.0 * (q23 + q01),
            q00 - q11 - q22 + q33,
        ];
        // A = R' M
        let mut a = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                a[3 * i + j] = r[i] * m[j] + r[3 + i] * m[3 + j] + r[6 + i] * m[6 + j];
            }
        }
        // the body-frame gradient skew(A) and the symmetric part S
        let g = [a[7] - a[5], a[2] - a[6], a[3] - a[1]];
        let sy = [
            a[0],
            a[4],
            a[8],
            0.5 * (a[1] + a[3]),
            0.5 * (a[2] + a[6]),
            0.5 * (a[5] + a[7]),
        ];
        let trace = sy[0] + sy[1] + sy[2];
        let inv_tr = 1.0 / (trace.abs() + MINVAL);
        let mut w;
        let mut w2;
        if let Some(ws) = solve_spd3(&sy, &g, ROT_EPS) {
            w = ws;
            w2 = w[0] * w[0] + w[1] * w[1] + w[2] * w[2];
            if w2 < ROT_EPS * ROT_EPS {
                // polish with the Newton step already at hand
                if w2 > 0.0 {
                    mul_quat_norm(&mut q, 1.0, 0.5 * w[0], 0.5 * w[1], 0.5 * w[2]);
                }
                break;
            }
            if w2 > MAX_NEWTON_ANGLE * MAX_NEWTON_ANGLE {
                w = [g[0] * inv_tr, g[1] * inv_tr, g[2] * inv_tr];
                w2 = w[0] * w[0] + w[1] * w[1] + w[2] * w[2];
            }
        } else {
            w = [g[0] * inv_tr, g[1] * inv_tr, g[2] * inv_tr];
            w2 = w[0] * w[0] + w[1] * w[1] + w[2] * w[2];
            if w2 < ROT_EPS * ROT_EPS {
                let sym = [
                    sy[0], sy[3], sy[4], sy[3], sy[1], sy[5], sy[4], sy[5], sy[2],
                ];
                let (eigval, eq) = eig3(&sym);
                let eigvec = quat_to_mat(eq);
                let e0 = eigval[0];
                if e0 <= trace + EIG_EPS * (e0.abs() + trace.abs() + MINVAL) {
                    break;
                }
                // a stationary point (minimum or saddle): half a turn about S's top eigenvector
                mul_quat_norm(&mut q, 0.0, eigvec[0], eigvec[3], eigvec[6]);
                continue;
            }
        }
        // the body-frame quaternion update (degree-6 Taylor for small angles)
        let (cw, sw);
        if w2 < TAYLOR_ANGLE * TAYLOR_ANGLE {
            cw = 1.0 - w2 * (0.125 - w2 * ((1.0 / 384.0) - w2 * (1.0 / 46080.0)));
            sw = 0.5 - w2 * ((1.0 / 48.0) - w2 * ((1.0 / 3840.0) - w2 * (1.0 / 645120.0)));
        } else {
            let wn = w2.sqrt();
            cw = (0.5 * wn).cos();
            sw = (0.5 * wn).sin() / wn;
        }
        mul_quat_norm(&mut q, cw, w[0] * sw, w[1] * sw, w[2] * sw);
    }
    *quat = q;
}

/// `flexInterpRotation` as `mju_flexGatherCellState` calls it: the
/// corotation of a cell from its deformation gradient at the centre, each
/// column divided by the cell's rest extent `dref` along it.
pub(super) fn cell_rotation(order: usize, xc: &[V3], dref: V3) -> Q4 {
    let mut mat = def_gradient([0.5; 3], xc, order);
    for col in 0..3 {
        if dref[col] > MINVAL {
            let inv = 1.0 / dref[col];
            mat[col] *= inv;
            mat[3 + col] *= inv;
            mat[6 + col] *= inv;
        }
    }
    let mut quat = [1.0, 0.0, 0.0, 0.0];
    mat2rot(&mut quat, &mat);
    quat_neg(quat)
}

/// `mju_defGradient`: the gradient at unit coordinates `p` of what the
/// nodes' values `xc` interpolate.
pub(super) fn def_gradient(p: V3, xc: &[V3], order: usize) -> [f64; 9] {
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
    mat
}

/// A cell's rest extent: its last corner's `flex_node0` less its first's.
pub(super) fn cell_dref(f: &Flex, ci: usize, cj: usize, ck: usize) -> V3 {
    let o = f.order;
    let (ny, nz) = (f.cellnum[1] * o + 1, f.cellnum[2] * o + 1);
    let g0 = (ci * o) * ny * nz + (cj * o) * nz + ck * o;
    let g1 = ((ci + 1) * o) * ny * nz + ((cj + 1) * o) * nz + (ck + 1) * o;
    sub(f.node0[g1], f.node0[g0])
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
    let npe = if f.shell {
        (order + 1).pow(2)
    } else {
        (order + 1).pow(3)
    };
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
                        gidx.push(
                            (ci * order + li) * ny * nz + (cj * order + lj) * nz + ck * order + lk,
                        );
                    }
                }
            }
            let xc: Vec<V3> = gidx.iter().map(|&g| xpos_g[g]).collect();
            let quat = cell_rotation(order, &xc, cell_dref(f, ci, cj, ck));
            (gidx, quat)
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
        // Less what has yielded, about the cell's first node.
        if f.plastic_mode != 0 {
            let sp = &d.rod_state[fi][6 * fe..6 * fe + 6];
            let first = f.node0[gidx[0]];
            for n in 0..npe {
                let dx = sub(f.node0[gidx[n]], first);
                displ[3 * n] -= sp[0] * dx[0] + sp[3] * dx[1] / 2.0 + sp[4] * dx[2] / 2.0;
                displ[3 * n + 1] -= sp[3] * dx[0] / 2.0 + sp[1] * dx[1] + sp[5] * dx[2] / 2.0;
                displ[3 * n + 2] -= sp[4] * dx[0] / 2.0 + sp[5] * dx[1] / 2.0 + sp[2] * dx[2];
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
        // A node at its own body's origin, on three slides nothing carries;
        // any other's force reaches the dofs above too.
        if m.bodies[b].dofnum == 3 && super::efm_flex::body_simple(m, b) && f.node[i] == [0.0; 3] {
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

/// Passive forces (`mj_springdamper`'s flex parts): bending and stretch
/// for elastic elements, then edge springs and dampers.
pub fn passive(m: &Model, d: &mut Data, spring: bool, damper: bool) {
    let metric_visc = m.opt.damper && super::efm::couplings(m) && d.efm.is_some();
    for fi in 0..m.flexes.len() {
        let f = &m.flexes[fi];
        // Particles' SPH viscosity, explicit unless the metric takes it.
        if f.dim == 0 {
            if damper
                && f.viscosity > 0.0
                && !f.rigid
                && !metric_visc
                && !(super::sleep::filtering(m, d)
                    && super::sleep::flex(m, d, fi) != super::sleep::State::Awake)
            {
                super::sph::passive(m, d, fi, !super::efm::is_metric(m));
            }
            continue;
        }
        // A rod's bending and twist (`mj_flexPassiveBend1D`).
        if f.dim == 1 && !f.rigid && f.order == 0 {
            super::rod::passive(m, d, fi, spring, damper);
        }
        if f.dim == 1 || f.rigid {
            continue;
        }
        if f.order > 0 && !f.shell {
            passive_interp(m, d, fi, spring, damper);
            continue;
        }
        // A cloth, a solid or a shell's cage: bending, then stretch.
        passive_bend(m, d, fi, spring, damper);
        passive_stretch(m, d, fi, spring, damper);
    }
    // The metric's SPH rows, unclipped: `−D·qvel`.
    if damper && metric_visc {
        let e = d.efm.take();
        if let Some(e) = &e {
            super::sph::metric_passive(&e.visc, &d.qvel, &mut d.qfrc_damper);
        }
        d.efm = e;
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

/// A quantity of an interpolated flex's nodes at its vertices
/// (`mj_flexInterpVert`).
pub fn interp_vert(f: &Flex, nodes: &[V3]) -> Vec<V3> {
    // A shell: each vertex from its four cage nodes.
    if let Some(cage) = &f.cage {
        return (0..cage.vertnode.len())
            .map(|v| {
                let (ni, w) = (&cage.vertnode[v], &cage.vertweight[v]);
                let (x0, x1, x2, x3) = (nodes[ni[0]], nodes[ni[1]], nodes[ni[2]], nodes[ni[3]]);
                [0, 1, 2].map(|k| w[0] * x0[k] + w[1] * x1[k] + w[2] * x2[k] + w[3] * x3[k])
            })
            .collect();
    }
    f.vert0
        .iter()
        .enumerate()
        .map(|(vi, c)| {
            let (local, idx) = cell_lookup(*c, f.cellnum, f.order, Some(vertcell_of(f, vi, *c)));
            let basis = basis_array(local, f.order);
            let mut res = [0.0; 3];
            for (j, &n) in idx.iter().enumerate() {
                res = add_scl(res, nodes[n], basis[j]);
            }
            res
        })
        .collect()
}

/// The nodes a vertex of an interpolated flex moves with, and their weights
/// (`mj_flexVertWeights`): zeros left out, a node met twice summed.
pub fn vert_weights(f: &Flex, v: usize) -> Vec<(usize, f64)> {
    let (idx, w) = match &f.cage {
        Some(cage) => (cage.vertnode[v].to_vec(), cage.vertweight[v].to_vec()),
        None => {
            let c = f.vert0[v];
            let (local, idx) = cell_lookup(c, f.cellnum, f.order, Some(vertcell_of(f, v, c)));
            (idx, basis_array(local, f.order))
        }
    };
    let mut out: Vec<(usize, f64)> = Vec::with_capacity(idx.len());
    for (n, w) in idx.into_iter().zip(w).filter(|x| x.1 != 0.0) {
        match out.iter_mut().find(|e| e.0 == n) {
            Some(e) => e.1 += w,
            None => out.push((n, w)),
        }
    }
    out
}

/// The vertices' world positions.
pub fn vert_xpos(m: &Model, d: &Data, fi: usize) -> Vec<V3> {
    let f = &m.flexes[fi];
    if f.cage.is_some() || (f.order > 0 && !f.shell && !f.vert0.is_empty()) {
        return interp_vert(f, &node_xpos(m, d, fi));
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
fn shell_pairs(
    elem: &[usize],
    dim: usize,
    nelem: usize,
) -> (Vec<usize>, Vec<[usize; 2]>, Vec<[usize; 3]>) {
    if dim == 0 {
        return (vec![0; nelem], Vec::new(), Vec::new());
    }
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
    let mut borderfrag = vec![false; total];
    let mut connect: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut cnt = 1;
    for n in 1..total {
        if frag[n - 1][..dim] == frag[n][..dim] {
            connect.push((frag[n - 1][dim], frag[n][dim], frag[n][..dim].to_vec()));
            cnt += 1;
        } else {
            if cnt == 1 {
                border[frag[n - 1][dim]] = true;
                borderfrag[n - 1] = true;
            }
            cnt = 1;
        }
    }
    if cnt == 1 && total > 0 {
        border[frag[total - 1][dim]] = true;
        borderfrag[total - 1] = true;
    }
    let shell = if dim == 3 {
        let of = |f: &Vec<usize>| [f[4], f[5], f[6]];
        frag.iter()
            .zip(&borderfrag)
            .filter(|x| *x.1)
            .map(|x| of(x.0))
            .collect()
    } else {
        Vec::new()
    };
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
    (layer, evpair, shell)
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
    let reach = super::rod::reach(f);
    let boxes: Vec<[f64; 6]> = (0..f.elem.len() / (dim + 1))
        .map(|e| elem_aabb(x, &f.elem[(dim + 1) * e..(dim + 1) * (e + 1)], reach))
        .collect();
    d.flexelem_aabb[fi] = boxes;
    // Left as it was when the midphase is off, also for what reads it then
    // (the IPC step, SDF geoms).
    if !m.opt.midphase {
        return;
    }
    let boxes = &d.flexelem_aabb[fi];
    let b = &f.bvh;
    let n = b.nodeid.len();
    let mut aabb = vec![[0.0; 6]; n];
    // The corners go up as they are, not through the rounded centres and
    // half-sizes of the nodes between.
    let mut corners = vec![([0.0f64; 3], [0.0f64; 3]); n];
    for i in (0..n).rev() {
        if b.nodeid[i] >= 0 {
            let a = boxes[b.nodeid[i] as usize];
            aabb[i] = a;
            corners[i] = (
                [0, 1, 2].map(|k| a[k] - a[k + 3]),
                [0, 1, 2].map(|k| a[k] + a[k + 3]),
            );
            continue;
        }
        let [(lo1, hi1), (lo2, hi2)] = b.child[i].map(|c| corners[c as usize]);
        let lo = [0, 1, 2].map(|k| lo1[k].min(lo2[k]));
        let hi = [0, 1, 2].map(|k| hi1[k].max(hi2[k]));
        for k in 0..3 {
            aabb[i][k] = 0.5 * (hi[k] + lo[k]);
            aabb[i][k + 3] = 0.5 * (hi[k] - lo[k]);
        }
        corners[i] = (lo, hi);
    }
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

/// `MetricTensor`: the element's 6×6 (or 3×3) metric in triangular form,
/// `stride` numbers per element (21 for triangles, 24 for tetrahedra).
fn metric(
    out: &mut [f64],
    t: usize,
    mu: f64,
    la: f64,
    basis: &[[f64; 9]],
    ne: usize,
    stride: usize,
) {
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
            out[stride * t + id] = mu * tr_ee[ne * a + b] + la * tr_e[b] * tr_e[a];
            id += 1;
        }
    }
}

/// The material axes of a triangle (`MaterialFrame2D`): along its plane,
/// where its first texture coordinate grows and the second holds, and
/// across that. None where the triangle or its texture is degenerate.
fn material_frame(x: [V3; 3], uv: [[f32; 2]; 3]) -> Option<(V3, V3)> {
    const MIN_SIN: f64 = 1e-6;
    let (e1, e2) = (sub(x[1], x[0]), sub(x[2], x[0]));
    let normal = cross(e1, e2);
    let area2 = dot(normal, normal).sqrt();
    if !(area2 > 0.0) {
        return None;
    }
    let t = uv.map(|t| t.map(|c| c as f64));
    let (du1, dv1) = (t[1][0] - t[0][0], t[1][1] - t[0][1]);
    let (du2, dv2) = (t[2][0] - t[0][0], t[2][1] - t[0][1]);
    let det = du1 * dv2 - du2 * dv1;
    let scale = (du1 * du1 + dv1 * dv1) * (du2 * du2 + dv2 * dv2);
    if !(det * det > MIN_SIN * MIN_SIN * scale) {
        return None;
    }
    let sign = if det > 0.0 { 1.0 } else { -1.0 };
    let d1: V3 = std::array::from_fn(|i| sign * (dv2 * e1[i] - dv1 * e2[i]));
    let norm = dot(d1, d1).sqrt();
    if !(norm > 0.0) {
        return None;
    }
    let d1 = d1.map(|c| c / norm);
    Some((d1, cross(normal, d1).map(|c| c / area2)))
}

/// A cage triangle's: along its quad's first edge, and across it.
fn quad_frame(x: &[V3], q: &[usize; 4]) -> Option<(V3, V3)> {
    let mut t1 = sub(x[q[1]], x[q[0]]);
    let mut normal = cross(t1, sub(x[q[3]], x[q[0]]));
    let l1 = normvec(&mut t1);
    if !(l1 > MINVAL && normvec(&mut normal) > MINVAL) {
        normal = cross(t1, sub(x[q[2]], x[q[0]]));
        if !(l1 > MINVAL && normvec(&mut normal) > MINVAL) {
            return None;
        }
    }
    let mut d2 = cross(normal, t1);
    normvec(&mut d2);
    Some((t1, d2))
}

/// `ComputeStiffness<Stencil2D>`: plane-stress Lamé parameters over the
/// triangle's area times the thickness; with `s = L² - L0²` the energy is
/// `s'Ks/4`, so Saint Venant-Kirchhoff takes `la = lambda / 2`. A shear
/// modulus given in the axes (d1, d2) makes the membrane orthotropic.
#[allow(clippy::too_many_arguments)]
fn stiffness_2d(
    out: &mut [f64],
    x: &[V3],
    v: &[usize],
    t: usize,
    e: f64,
    nu: f64,
    thickness: f64,
    shear: Option<(f64, V3, V3)>,
) {
    const EDGE2FACE: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
    const FACE: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
    let volume = volume_2d(x, v);
    let measure = volume.abs() * thickness;
    let mu = e / (2.0 * (1.0 + nu));
    let lambda = e * nu / (1.0 - nu * nu);
    let mu_k = mu * measure;
    let la_k = lambda / 2.0 * measure;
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
    metric(out, t, mu_k, la_k, &basis, 3, 21);
    // 2·(G − mu)·measure·E₁₂² more energy: with q_e = d1'·basis_e·d2, the
    // metric gains 2·(G − mu)·measure·q·q'.
    if let Some((g, d1, d2)) = shear {
        let mut q = [0.0; 3];
        for k in 0..3 {
            for i in 0..3 {
                for j in 0..3 {
                    q[k] += d1[i] * basis[k][3 * i + j] * d2[j];
                }
            }
        }
        let delta = 2.0 * (g - mu) * measure;
        let mut id = 0;
        for a in 0..3 {
            for b in a..3 {
                out[21 * t + id] += delta * q[a] * q[b];
                id += 1;
            }
        }
    }
}

/// `ComputeStiffness<Stencil3D>`: the tetrahedron's record is 24 numbers,
/// the metric in the first 21 (the last three are the stable Neo-Hookean
/// coefficients, zero for Saint Venant-Kirchhoff).
fn stiffness_3d(out: &mut [f64], x: &[V3], v: &[usize], t: usize, e: f64, nu: f64) {
    const EDGE2FACE: [[usize; 2]; 6] = [[2, 3], [1, 3], [2, 1], [1, 0], [0, 2], [0, 3]];
    const FACE: [[usize; 3]; 4] = [[2, 1, 0], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
    let volume = volume_3d(x, v);
    let measure = volume.abs();
    let mu = e / (2.0 * (1.0 + nu));
    let lambda = e * nu / ((1.0 + nu) * (1.0 - 2.0 * nu));
    let mu_k = mu * measure;
    let la_k = lambda / 2.0 * measure;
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
    metric(out, t, mu_k, la_k, &basis, 6, 24);
}

/// `mjSHELL_BEND_SIZE`: the upper triangle of a triangle's 3×3 bending
/// matrix.
pub const SHELL_BEND_SIZE: usize = 6;

/// `ComputeShellBending`: area-weighted Crouzeix-Raviart bending. The
/// record is each edge's rest dihedral angle (0 on the border), then per
/// triangle the upper triangle of `M_T = A_T·Bᵀ·C·B`, indexed by the
/// triangle's edges. `flaps` are each edge's four vertices (the edge's
/// two, then the opposite ones; -1 none).
fn cr1_bending(
    pos: &[V3],
    elem: &[usize],
    edgeidx: &[usize],
    flaps: &[[i64; 4]],
    rigidity: f64,
    poisson: f64,
) -> Vec<f64> {
    let ntri = elem.len() / 3;
    let nedge = flaps.len();
    let mut bending = vec![0.0; nedge + SHELL_BEND_SIZE * ntri];
    // Rest areas and unit normals.
    let mut tri_area = vec![0.0; ntri];
    let mut tri_nrm = vec![[0.0; 3]; ntri];
    for t in 0..ntri {
        let (p0, p1, p2) = (pos[elem[3 * t]], pos[elem[3 * t + 1]], pos[elem[3 * t + 2]]);
        let cr = cross(sub(p1, p0), sub(p2, p0));
        let len = dot(cr, cr).sqrt();
        if len > MINVAL {
            tri_area[t] = 0.5 * len;
            tri_nrm[t] = [cr[0] / len, cr[1] / len, cr[2] / len];
        }
    }
    // Each edge's two triangles, by its flap vertices.
    let mut edge_tris = vec![[-1i64; 2]; nedge];
    for t in 0..ntri {
        for k in 0..3 {
            let ei = edgeidx[3 * t + k];
            let opp = elem[3 * t + k] as i64;
            if flaps[ei][2] == opp && edge_tris[ei][0] < 0 {
                edge_tris[ei][0] = t as i64;
            } else if flaps[ei][3] == opp && edge_tris[ei][1] < 0 {
                edge_tris[ei][1] = t as i64;
            }
        }
    }
    // Rest dihedral angles, as `mj_dihedralAngleGrad` measures them.
    for e in 0..nedge {
        let v = flaps[e];
        if v[3] < 0 {
            continue;
        }
        let (x0, x1, x2, x3) = (
            pos[v[0] as usize],
            pos[v[1] as usize],
            pos[v[2] as usize],
            pos[v[3] as usize],
        );
        let e0 = sub(x1, x0);
        let e1 = sub(x2, x0);
        let e2 = sub(x3, x0);
        let n1 = cross(e0, e1);
        let n2 = cross(e2, e0);
        let l2 = dot(e0, e0);
        let n1_sq = dot(n1, n1);
        let n2_sq = dot(n2, n2);
        if l2 <= MINVAL * MINVAL || n1_sq <= MINVAL * MINVAL || n2_sq <= MINVAL * MINVAL {
            continue;
        }
        let n1xn2 = cross(n1, n2);
        let s = dot(n1xn2, e0) / l2.sqrt();
        let c = dot(n1, n2);
        let th0 = s.atan2(c);
        if th0.is_finite() {
            bending[e] = th0;
        }
    }
    // Per triangle, the shape-operator strain map B and its matrix.
    for t in 0..ntri {
        let a_t = tri_area[t];
        if a_t <= MINVAL {
            continue;
        }
        let (p0, p1, p2) = (pos[elem[3 * t]], pos[elem[3 * t + 1]], pos[elem[3 * t + 2]]);
        let mut u_hat = sub(p1, p0);
        let u_len = dot(u_hat, u_hat).sqrt();
        if u_len <= MINVAL {
            continue;
        }
        u_hat[0] /= u_len;
        u_hat[1] /= u_len;
        u_hat[2] /= u_len;
        let n_hat = tri_nrm[t];
        let v_hat = cross(n_hat, u_hat);
        let dp2 = sub(p2, p0);
        let pts_2d = [[0.0, 0.0], [u_len, 0.0], [dot(dp2, u_hat), dot(dp2, v_hat)]];
        let mut b = [[0.0; 3]; 3];
        for k in 0..3 {
            let ei = edgeidx[3 * t + k];
            if flaps[ei][3] < 0 {
                continue;
            }
            let side = if edge_tris[ei][0] == t as i64 {
                0
            } else if edge_tris[ei][1] == t as i64 {
                1
            } else {
                continue;
            };
            let t_other = edge_tris[ei][1 - side];
            if t_other < 0 {
                continue;
            }
            let area_sum = a_t + tri_area[t_other as usize];
            if area_sum <= MINVAL {
                continue;
            }
            let [a_l, b_l] = ELEDGE[1][k];
            let ex = pts_2d[b_l][0] - pts_2d[a_l][0];
            let ey = pts_2d[b_l][1] - pts_2d[a_l][1];
            let lk = (ex * ex + ey * ey).sqrt();
            if lk <= MINVAL {
                continue;
            }
            let nu_u = ey / lk;
            let nu_v = -ex / lk;
            // The dihedral's sign in this triangle's convention.
            let fv = flaps[ei];
            let fx0 = pos[fv[0] as usize];
            let fe0 = sub(pos[fv[1] as usize], fx0);
            let n_flap = if side == 0 {
                cross(fe0, sub(pos[fv[2] as usize], fx0))
            } else {
                cross(sub(pos[fv[3] as usize], fx0), fe0)
            };
            let sgn = if dot(n_hat, n_flap) >= 0.0 { 1.0 } else { -1.0 };
            let coeff = sgn * lk / area_sum;
            b[0][k] = coeff * nu_u * nu_u;
            b[1][k] = coeff * nu_v * nu_v;
            b[2][k] = coeff * nu_u * nu_v;
        }
        let mut mt = [0.0; 6];
        let scale = a_t * rigidity;
        let mut idx = 0;
        let mut ok = true;
        for i in 0..3 {
            for j in i..3 {
                let val = scale
                    * (b[0][i] * b[0][j]
                        + b[1][i] * b[1][j]
                        + poisson * (b[0][i] * b[1][j] + b[1][i] * b[0][j])
                        + 2.0 * (1.0 - poisson) * b[2][i] * b[2][j]);
                if !val.is_finite() {
                    ok = false;
                }
                mt[idx] = val;
                idx += 1;
            }
        }
        if ok {
            bending[nedge + SHELL_BEND_SIZE * t..nedge + SHELL_BEND_SIZE * t + 6]
                .copy_from_slice(&mt);
        }
    }
    bending
}
