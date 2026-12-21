//! The flexes' part of the discrete integrator's metric
//! (`engine_derivative.c`): the elastic stiffness of cloths, solids, rods,
//! shells' cages and interpolated volumes as 3×3 blocks between their
//! points, assembled into a matrix over the dofs, or applied to a vector
//! without one.

use super::efm::{damping, scales, Csr};
use super::flex::{
    cell_dref, cell_nodes, cell_rotation, dihedral_angle_grad, node_xpos, stretch_tension, Flex,
};
use super::math::*;
use super::model::*;
use super::{rod, Data};
use std::collections::BTreeSet;
use threers::loaders::robot::SolverKind;

/// What of the assembled stiffness is fixed with the model: which flexes it
/// holds and the pattern it couples their points in.
#[derive(Debug, Clone, Default)]
pub struct Pattern {
    /// The flexes with a block in it.
    pub has: Vec<bool>,
    /// Some flex hangs on more than free points: every one is pulled back
    /// through its points' Jacobians (`EFM_ACTIVE_GENERAL`).
    pub general: bool,
    /// The points' bodies, ascending, each one's slot, the dofs that move
    /// it, and the slots its stiffness reaches, itself among them.
    body: Vec<usize>,
    slot: Vec<Option<usize>>,
    chain: Vec<Vec<usize>>,
    neigh: Vec<Vec<usize>>,
    /// The rows; no values.
    pub rows: Csr,
}

/// A flex's points, edges and triangles, or a shrink-wrapped shell's cage's.
pub struct Mesh<'a> {
    pub bodies: &'a [usize],
    pub edges: &'a [[usize; 2]],
    pub flaps: &'a [[i64; 2]],
    pub elem: &'a [usize],
    pub elemedge: &'a [usize],
    pub rest: &'a [f64],
    pub dim: usize,
}

pub fn mesh(f: &Flex) -> Mesh<'_> {
    match &f.cage {
        Some(c) => Mesh {
            bodies: &f.nodebody,
            edges: &c.edges,
            flaps: &c.flaps,
            elem: &c.elem,
            elemedge: &c.elemedge,
            rest: &c.len0,
            dim: 2,
        },
        None => Mesh {
            bodies: if f.order > 0 {
                &f.nodebody
            } else {
                &f.vertbody
            },
            edges: &f.edges,
            flaps: &f.flaps,
            elem: &f.elem,
            elemedge: &f.elemedge,
            rest: &f.edge_length0,
            dim: f.dim,
        },
    }
}

/// Those points' places.
fn points(m: &Model, d: &Data, fi: usize) -> Vec<V3> {
    if m.flexes[fi].order > 0 {
        node_xpos(m, d, fi)
    } else {
        d.flexvert_xpos[fi].clone()
    }
}

/// `flexRod_active`: a rod that bends.
pub fn rod_active(f: &Flex) -> bool {
    f.dim == 1 && f.order == 0 && !f.rigid && !f.rod.is_empty()
}

/// Whether a cloth's or a cage's triangles carry a bending record.
pub fn bends(f: &Flex) -> bool {
    !f.rigid && (f.cage.is_some() || (f.order == 0 && f.dim == 2)) && !f.bending.is_empty()
}

/// `mj_flexHasStiffness` of a flex that is no interpolated volume.
pub fn stretches(f: &Flex) -> bool {
    !f.rigid
        && if f.cage.is_some() {
            f.stiffness.chunks_exact(21).any(|k| k[0] != 0.0)
        } else {
            f.order == 0 && f.dim >= 2 && f.stiffness.first().is_some_and(|k| *k != 0.0)
        }
}

/// `mjd_flexStiff_activeGen`: stiffness other than a volume's cells'.
pub fn active(f: &Flex) -> bool {
    rod_active(f) || bends(f) || stretches(f)
}

/// `mjd_flexInterp_processed`: an interpolated volume's cells have some.
pub fn interp_processed(f: &Flex) -> bool {
    f.order > 0
        && f.cage.is_none()
        && !f.rigid
        && f.edge_equality != 3
        && f.cell_stiffness
            .iter()
            .any(|k| k.first().is_some_and(|x| *x != 0.0))
}

/// `mj_flexBodySimple`: three slides along the axes in order, under a
/// body that does not move.
pub fn body_simple(m: &Model, b: usize) -> bool {
    let b = &m.bodies[m.bodies[b].weldid];
    b.dofnum == 3
        && b.jntnum == 3
        && m.bodies[m.bodies[b.parent].weldid].dofnum == 0
        && (0..3).all(|j| {
            let jnt = &m.joints[b.jntadr + j];
            jnt.ty == JointType::Slide
                && (0..3).all(|k| (jnt.axis[k] - if j == k { 1.0 } else { 0.0 }).abs() <= MINVAL)
        })
}

/// `mj_flexSimple`: every point fixed, or such a body's.
pub fn simple(m: &Model, f: &Flex) -> bool {
    !interp_volume(f)
        && mesh(f)
            .bodies
            .iter()
            .all(|&b| m.bodies[m.bodies[b].weldid].dofnum == 0 || body_simple(m, b))
}

fn interp_volume(f: &Flex) -> bool {
    f.order > 0 && f.cage.is_none()
}

/// `mjd_flexInterpAssemblable`: every volume's nodes are fixed or slide
/// along three axes.
pub fn interp_assemblable(m: &Model) -> bool {
    m.flexes.iter().filter(|f| interp_processed(f)).all(|f| {
        f.nodebody.iter().all(|&b| {
            let w = m.bodies[b].weldid;
            m.bodies[w].dofnum == 0 || (m.body_simple[w] == 2 && m.bodies[w].dofnum == 3)
        })
    })
}

/// `effSimpleTriple`: dof `i` is the first of a free point's three.
pub fn simple_triple(m: &Model, i: usize) -> bool {
    if i + 3 > m.nv {
        return false;
    }
    let w = m.bodies[m.dofs[i].body].weldid;
    let b = &m.bodies[w];
    b.dofadr == i && b.dofnum == 3 && (m.body_simple[w] == 2 || body_simple(m, w))
}

/// A volume cell's place along each axis.
fn cell(f: &Flex, c: usize) -> [usize; 3] {
    let [_, cy, cz] = f.cellnum;
    [c / (cy * cz), (c / cz) % cy, c % cz]
}

/// The cells with stiffness, and their nodes.
fn cells(f: &Flex) -> impl Iterator<Item = (usize, Vec<usize>)> + '_ {
    f.cell_stiffness
        .iter()
        .enumerate()
        .filter(|(_, k)| k.first().is_some_and(|x| *x != 0.0))
        .map(|(c, _)| (c, cell_nodes(f.order, f.cellnum, cell(f, c))))
}

/// `mj_shellBendPatch`: a triangle's vertices and those across its edges.
pub fn bend_patch(f: &Mesh, t: usize) -> Vec<usize> {
    let elem = &f.elem[3 * t..3 * t + 3];
    let mut patch = elem.to_vec();
    for k in 0..3 {
        let flap = f.flaps[f.elemedge[3 * t + k]];
        if flap[1] < 0 {
            continue;
        }
        let opp = if flap[0] == elem[k] as i64 {
            flap[1]
        } else if flap[1] == elem[k] as i64 {
            flap[0]
        } else {
            continue;
        };
        if !patch.contains(&(opp as usize)) {
            patch.push(opp as usize);
        }
    }
    patch
}

/// A rod's hinges' vertices: three, or a hinge pair's four
/// (`mj_rodHingeVert`).
pub fn hinge_verts(f: &Flex) -> impl Iterator<Item = Vec<usize>> + '_ {
    f.rod[1..].chunks_exact(rod::HINGE).map(|h| {
        let n = if h[3] < 0.0 { 3 } else { 4 };
        h[..n].iter().map(|&v| v as usize).collect()
    })
}

/// The dofs moving a body, ascending (`mj_bodyChain`).
fn body_chain(m: &Model, b: usize) -> Vec<usize> {
    let w = &m.bodies[m.bodies[b].weldid];
    let mut out = Vec::new();
    let mut i = (w.dofnum > 0).then(|| w.dofadr + w.dofnum - 1);
    while let Some(k) = i {
        out.push(k);
        i = m.dofs[k].parent;
    }
    out.reverse();
    out
}

/// The pattern of the assembled stiffness (`flexStiffAssembleSimple`,
/// `flexStiffAssembleGeneral`). Free points' blocks under any solver; under
/// Newton, whose Hessian is explicit, every flex as soon as one needs it.
pub fn pattern(m: &Model) -> Pattern {
    let nbody = m.bodies.len();
    let asm = interp_assemblable(m);
    let general = m.opt.solver == SolverKind::Newton
        && (!asm || m.flexes.iter().any(|f| active(f) && !simple(m, f)));
    let mut p = Pattern {
        has: m
            .flexes
            .iter()
            .map(|f| {
                (active(f) && (general || simple(m, f)))
                    || (interp_processed(f) && (general || asm))
            })
            .collect(),
        general,
        slot: vec![None; nbody],
        ..Default::default()
    };
    let weld = |b: usize| m.bodies[b].weldid;
    let mut used = vec![false; nbody];
    for (f, _) in m.flexes.iter().zip(&p.has).filter(|x| *x.1) {
        for &b in mesh(f).bodies {
            let n = m.bodies[weld(b)].dofnum;
            used[weld(b)] |= n == 3 || (general && n > 0);
        }
    }
    for b in (0..nbody).filter(|&b| used[b]) {
        p.slot[b] = Some(p.body.len());
        p.body.push(b);
        p.chain.push(body_chain(m, b));
    }
    let mut neigh: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); p.body.len()];
    let mut clique = |bodies: &mut dyn Iterator<Item = usize>| {
        let s: Vec<usize> = bodies.filter_map(|b| p.slot[weld(b)]).collect();
        for &a in &s {
            neigh[a].extend(&s);
        }
    };
    for (f, _) in m.flexes.iter().zip(&p.has).filter(|x| *x.1) {
        let g = mesh(f);
        if interp_processed(f) {
            for (_, nodes) in cells(f) {
                clique(&mut nodes.into_iter().map(|n| g.bodies[n]));
            }
        } else if rod_active(f) {
            for v in hinge_verts(f) {
                clique(&mut v.into_iter().map(|v| g.bodies[v]));
            }
        } else {
            if bends(f) {
                for t in 0..g.elem.len() / 3 {
                    clique(&mut bend_patch(&g, t).into_iter().map(|v| g.bodies[v]));
                }
            }
            if stretches(f) {
                for ed in g.edges {
                    clique(&mut ed.iter().map(|&v| g.bodies[v]));
                }
            }
        }
    }
    p.neigh = neigh.into_iter().map(|s| s.into_iter().collect()).collect();
    // A dof's row: the dofs of every point coupled to one it moves.
    let mut row: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); m.nv];
    for (s, n) in p.neigh.iter().enumerate() {
        for &i in &p.chain[s] {
            for &j in n {
                row[i].extend(&p.chain[j]);
            }
        }
    }
    for r in row {
        p.rows.rowadr.push(p.rows.colind.len());
        p.rows.rownnz.push(r.len());
        p.rows.colind.extend(r);
    }
    p
}

/// `mji_mulMatMat3`.
fn mm3(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[3 * i + j] = a[3 * i] * b[j] + a[3 * i + 1] * b[3 + j] + a[3 * i + 2] * b[6 + j];
        }
    }
    r
}

/// `mji_mulMatTMat3`: `aᵀ·b`.
fn mtm3(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[3 * i + j] = a[i] * b[j] + a[3 + i] * b[3 + j] + a[6 + i] * b[6 + j];
        }
    }
    r
}

fn transpose(a: &[f64; 9]) -> [f64; 9] {
    [a[0], a[3], a[6], a[1], a[4], a[7], a[2], a[5], a[8]]
}

fn scale9(a: &[f64; 9], s: f64) -> [f64; 9] {
    a.map(|x| s * x)
}

/// `K` being filled, and what turns its blocks.
struct Fill<'a> {
    d: &'a Data,
    p: &'a Pattern,
    k: Csr,
    /// Each slot's slide axes are the world's.
    eye: Vec<bool>,
}

impl Fill<'_> {
    /// Add `scale·b` at the block of slots `i`, `j`.
    fn add(&mut self, i: usize, j: usize, b: &[f64; 9], scale: f64) {
        let p = 3 * self.p.neigh[i].binary_search(&j).unwrap();
        for r in 0..3 {
            let row = self.p.chain[i][r];
            if self.k.rownnz[row] == 0 {
                continue;
            }
            for c in 0..3 {
                self.k.val[self.k.rowadr[row] + p + c] += scale * b[3 * r + c];
            }
        }
    }

    /// A block between two points in the world frame, in their slides' axes.
    fn turned(&self, i: usize, j: usize, b: &[f64; 9]) -> [f64; 9] {
        if self.eye[i] && self.eye[j] {
            return *b;
        }
        mtm3(
            &self.d.xmat[self.p.body[i]],
            &mm3(b, &self.d.xmat[self.p.body[j]]),
        )
    }

    /// Add `Jᵢᵀ·b·Jⱼ` over the dofs that move the two points
    /// (`flexScatterBlockGen`).
    fn pull(&mut self, (ci, ji): (&[usize], &[V3]), (cj, jj): (&[usize], &[V3]), b: &[f64; 9]) {
        let t: Vec<V3> = jj
            .iter()
            .map(|x| {
                std::array::from_fn(|r| b[3 * r] * x[0] + b[3 * r + 1] * x[1] + b[3 * r + 2] * x[2])
            })
            .collect();
        for (&row, g) in ci.iter().zip(ji) {
            let (a, n) = (self.k.rowadr[row], self.k.rownnz[row]);
            if n == 0 {
                continue;
            }
            let rc = &self.k.colind[a..a + n];
            let mut pos = 0;
            for (c, t) in cj.iter().zip(&t) {
                pos += rc[pos..].partition_point(|x| x < c);
                if rc.get(pos) == Some(c) {
                    self.k.val[a + pos] += g[0] * t[0] + g[1] * t[1] + g[2] * t[2];
                }
            }
        }
    }
}

/// How the dofs move a point of a body (`flexPointMap`): each one's column
/// of the point's Jacobian. A body of slides alone takes its axes from cdof
/// in order; any other walks the dofs moving it from the last.
fn columns(m: &Model, d: &Data, body: usize, point: V3) -> Vec<(usize, V3)> {
    let w = m.bodies[body].weldid;
    let wb = &m.bodies[w];
    if wb.dofnum == 0 {
        return Vec::new();
    }
    if m.body_simple[w] == 2 {
        return (wb.dofadr..wb.dofadr + wb.dofnum)
            .map(|k| (k, [d.cdof[k][3], d.cdof[k][4], d.cdof[k][5]]))
            .collect();
    }
    let offset = sub(point, d.subtree_com[wb.rootid]);
    let mut out = Vec::new();
    let mut i = Some(wb.dofadr + wb.dofnum - 1);
    while let Some(k) = i {
        let c = &d.cdof[k];
        out.push((
            k,
            add(cross([c[0], c[1], c[2]], offset), [c[3], c[4], c[5]]),
        ));
        i = m.dofs[k].parent;
    }
    out
}

/// `shellBendEdgeGrads`: the dihedral angles' gradients across interior edges.
fn bend_grads(g: &Mesh, xpos: &[V3]) -> Vec<Option<[V3; 4]>> {
    (g.edges.iter().zip(g.flaps))
        .map(|(ed, fl)| {
            if fl[1] == -1 {
                return None;
            }
            dihedral_angle_grad(
                xpos[ed[0]],
                xpos[ed[1]],
                xpos[fl[0] as usize],
                xpos[fl[1] as usize],
                false,
            )
            .map(|x| x.1)
        })
        .collect()
}

/// A triangle's bending: its patch of up to six vertices, the gradients `G`
/// of its edges' three angles over it, and `M·G`.
type Bend = (Vec<usize>, [[V3; 6]; 3], [[V3; 6]; 3]);

/// `shellBendTriPatch`; the stiffness is `Gᵀ·M·G`.
fn tri_bend(g: &Mesh, grads: &[Option<[V3; 4]>], mt: &[f64], t: usize) -> Option<Bend> {
    if mt.iter().all(|x| *x == 0.0) {
        return None;
    }
    let patch = bend_patch(g, t);
    let mut gr = [[[0.0; 3]; 6]; 3];
    let mut any = false;
    for k in 0..3 {
        let ei = g.elemedge[3 * t + k];
        let Some(grad) = &grads[ei] else { continue };
        let v = g.elem[3 * t + k] as i64;
        let (ed, fl) = (g.edges[ei], g.flaps[ei]);
        if fl[0] != v && fl[1] != v {
            continue;
        }
        for (a, ev) in [ed[0], ed[1], fl[0] as usize, fl[1] as usize]
            .into_iter()
            .enumerate()
        {
            if let Some(p) = patch.iter().position(|&x| x == ev) {
                for c in 0..3 {
                    gr[k][p][c] += grad[a][c];
                }
            }
        }
        any = true;
    }
    if !any {
        return None;
    }
    let mut mg = [[[0.0; 3]; 6]; 3];
    for p in 0..patch.len() {
        for c in 0..3 {
            let (g0, g1, g2) = (gr[0][p][c], gr[1][p][c], gr[2][p][c]);
            mg[0][p][c] = mt[0] * g0 + mt[1] * g1 + mt[2] * g2;
            mg[1][p][c] = mt[1] * g0 + mt[3] * g1 + mt[4] * g2;
            mg[2][p][c] = mt[2] * g0 + mt[4] * g1 + mt[5] * g2;
        }
    }
    Some((patch, gr, mg))
}

fn bend_block(gr: &[[V3; 6]; 3], mg: &[[V3; 6]; 3], i: usize, j: usize) -> [f64; 9] {
    std::array::from_fn(|x| {
        let (r, c) = (x / 3, x % 3);
        gr[0][i][r] * mg[0][j][c] + gr[1][i][r] * mg[1][j][c] + gr[2][i][r] * mg[2][j][c]
    })
}

/// A triangle's edges by their ends (`mj_stretchEdges`), and each vertex's
/// edges with the sign it enters them by; a tetrahedron's edges.
const EDGES: [[usize; 2]; 3] = [[1, 2], [2, 0], [0, 1]];
const VERT_EDGES: [[usize; 2]; 3] = [[1, 2], [0, 2], [0, 1]];
const VERT_SIGNS: [[f64; 2]; 3] = [[-1.0, 1.0], [1.0, -1.0], [-1.0, 1.0]];
const EDGES3: [[usize; 2]; 6] = [[0, 1], [1, 2], [2, 0], [2, 3], [0, 3], [1, 3]];

/// `stretchEdgeBlock3`: `Σ uₖ·qₖᵀ` less the tension on the diagonal, or that
/// transposed, added to an edge's block.
fn edge_block(off: &mut [f64; 9], flip: bool, tension: f64, u: [V3; 3], q: [V3; 3]) {
    let col: [V3; 3] = std::array::from_fn(|k| {
        std::array::from_fn(|r| u[0][r] * q[0][k] + u[1][r] * q[1][k] + u[2][r] * q[2][k])
    });
    for r in 0..3 {
        for c in 0..3 {
            let x = if flip { col[r][c] } else { col[c][r] };
            off[3 * r + c] += if r == c { x + -tension } else { x };
        }
    }
}

/// `stretchElemHessian3D`: a tetrahedron's six edges' blocks.
fn tet_hessian(
    off: &mut [[f64; 9]],
    edges: &[[usize; 2]],
    te: &[usize],
    vert: &[usize],
    e: &[V3; 6],
    p: &[f64],
    tension: &[f64; 6],
) {
    // p_a·e_a − p_b·e_b + p_c·e_c, and the same summed.
    let mix = |a: usize, ea: usize, b: usize, eb: usize, c: usize, ec: usize| -> V3 {
        std::array::from_fn(|x| p[a] * e[ea][x] - p[b] * e[eb][x] + p[c] * e[ec][x])
    };
    let sum = |a: usize, b: usize, c: usize| -> V3 {
        std::array::from_fn(|x| p[a] * e[3][x] + p[b] * e[4][x] + p[c] * e[5][x])
    };
    let two = |k: usize, s: f64| scl(e[k], s);
    let mut block = |k: usize, v: usize, u: [V3; 3], q: [V3; 3]| {
        let id = te[k];
        edge_block(&mut off[id], edges[id][0] != vert[v], tension[k], u, q);
    };
    let q = [
        mix(1, 1, 0, 0, 5, 5),
        mix(7, 1, 2, 0, 14, 5),
        mix(9, 1, 4, 0, 19, 5),
    ];
    block(0, 0, [two(0, 2.0), two(2, -2.0), two(4, 2.0)], q);
    let q = [
        mix(2, 2, 1, 1, 3, 3),
        mix(7, 2, 6, 1, 8, 3),
        mix(14, 2, 10, 1, 17, 3),
    ];
    block(1, 1, [two(0, -2.0), two(1, 2.0), two(5, 2.0)], q);
    let q = [
        mix(1, 0, 7, 2, 9, 4),
        mix(2, 0, 11, 2, 13, 4),
        mix(3, 0, 12, 2, 16, 4),
    ];
    block(2, 2, [two(1, -2.0), two(2, 2.0), two(3, 2.0)], q);
    let (r0, r1, r2) = (sum(3, 4, 5), sum(8, 9, 10), sum(12, 13, 14));
    let (r3, r4, r5) = (sum(15, 16, 17), sum(16, 18, 19), sum(17, 19, 20));
    block(
        3,
        2,
        [two(1, 2.0), two(2, -2.0), two(3, -2.0)],
        [r1, r2, r3],
    );
    block(
        4,
        0,
        [two(0, -2.0), two(2, 2.0), two(4, -2.0)],
        [r0, r2, r4],
    );
    block(
        5,
        1,
        [two(0, 2.0), two(1, -2.0), two(5, -2.0)],
        [r0, r1, r5],
    );
}

/// The stretch of a flex's elements (`mj_flexHessian`, `mj_flexCageHessian`): a
/// block per edge, and per point less the sums of its edges', packed by the
/// upper triangle; the tension's geometric part only where taut.
fn hessian(d: &Data, f: &Flex, fi: usize, g: &Mesh, xpos: &[V3]) -> (Vec<[f64; 6]>, Vec<[f64; 9]>) {
    let dsq: Vec<f64> = if f.cage.is_some() {
        Vec::new()
    } else {
        let len = &d.flexedge_length[fi];
        (0..g.edges.len())
            .map(|e| len[e] * len[e] - g.rest[e] * g.rest[e])
            .collect()
    };
    // Less what has yielded of each element's edges.
    stretch_hessian(
        f,
        g,
        xpos,
        &dsq,
        super::flex_plastic::stretch_state(f, d, fi),
    )
}

/// `mj_flexHessianMul`: a flex's stretch Hessian times a vector on its
/// points, scaled and added to `out`.
pub fn stretch_mul(d: &Data, f: &Flex, fi: usize, out: &mut [V3], w: &[V3], scale: f64) {
    let g = mesh(f);
    let (diag, off) = hessian(d, f, fi, &g, &d.flexvert_xpos[fi]);
    mul_blocks(g.edges, &diag, &off, out, w, scale);
}

fn mul_blocks(
    edges: &[[usize; 2]],
    diag: &[[f64; 6]],
    off: &[[f64; 9]],
    out: &mut [V3],
    w: &[V3],
    scale: f64,
) {
    for (v, a) in diag.iter().enumerate() {
        let x = w[v];
        out[v][0] += scale * (a[0] * x[0] + a[1] * x[1] + a[2] * x[2]);
        out[v][1] += scale * (a[1] * x[0] + a[3] * x[1] + a[4] * x[2]);
        out[v][2] += scale * (a[2] * x[0] + a[4] * x[1] + a[5] * x[2]);
    }
    for (v, a) in edges.iter().zip(off) {
        let (x, y) = (w[v[0]], w[v[1]]);
        for r in 0..3 {
            out[v[0]][r] += scale * (a[3 * r] * y[0] + a[3 * r + 1] * y[1] + a[3 * r + 2] * y[2]);
            out[v[1]][r] += scale * (a[r] * x[0] + a[3 + r] * x[1] + a[6 + r] * x[2]);
        }
    }
}

/// The diagonal of a cage's at rest.
pub fn cage_rest_diag(f: &Flex) -> Vec<[f64; 6]> {
    stretch_hessian(f, &mesh(f), &f.node0, &[], None).0
}

fn stretch_hessian(
    f: &Flex,
    g: &Mesh,
    xpos: &[V3],
    dsq: &[f64],
    yielded: Option<&[f64]>,
) -> (Vec<[f64; 6]>, Vec<[f64; 9]>) {
    let k = &f.stiffness;
    let mut off = vec![[0.0; 9]; g.edges.len()];
    for t in 0..g.elem.len() / (g.dim + 1) {
        let vert = &g.elem[(g.dim + 1) * t..(g.dim + 1) * (t + 1)];
        if g.dim == 3 {
            let p = &k[24 * t..24 * t + 24];
            let te = &g.elemedge[6 * t..6 * t + 6];
            let edges: [V3; 6] =
                std::array::from_fn(|e| sub(xpos[vert[EDGES3[e][0]]], xpos[vert[EDGES3[e][1]]]));
            let s = std::array::from_fn(|e| dsq[te[e]] - yielded.map_or(0.0, |y| y[6 * t + e]));
            if f.neo_hookean() {
                // The material's whole, projected; a block from each edge's
                // first end to its second.
                let x0 = std::array::from_fn(|i| f.vert0[vert[i]]);
                let h = super::snh::project(p, &edges, &s, &x0, f.size);
                for e in 0..6 {
                    let [mut i, mut j] = EDGES3[e];
                    if g.edges[te[e]][0] != vert[i] {
                        std::mem::swap(&mut i, &mut j);
                    }
                    for (o, b) in off[te[e]].iter_mut().zip(h.block(i, j)) {
                        *o += b;
                    }
                }
                continue;
            }
            let tension = stretch_tension(p, &s, 6).map(|x| x.max(0.0));
            tet_hessian(&mut off, g.edges, te, vert, &edges, p, &tension);
            continue;
        }
        let p = &k[21 * t..21 * t + 21];
        let te = &g.elemedge[3 * t..3 * t + 3];
        let metric = [[p[0], p[1], p[2]], [p[1], p[3], p[4]], [p[2], p[4], p[5]]];
        let edges: [V3; 3] =
            std::array::from_fn(|e| sub(xpos[vert[EDGES[e][0]]], xpos[vert[EDGES[e][1]]]));
        let mut s = [0.0; 6];
        for e in 0..3 {
            s[e] = match dsq.get(te[e]) {
                Some(x) => *x,
                None => dot(edges[e], edges[e]) - g.rest[te[e]] * g.rest[te[e]],
            };
        }
        if let Some(y) = yielded {
            for e in 0..3 {
                s[e] -= y[3 * t + e];
            }
        }
        let tension = stretch_tension(p, &s, 3);
        for e in 0..3 {
            let [mut i, mut j] = EDGES[e];
            if g.edges[te[e]][0] != vert[i] {
                std::mem::swap(&mut i, &mut j);
            }
            let mut col = [[0.0; 3]; 3];
            for ia in 0..2 {
                let a = VERT_EDGES[i][ia];
                let sa2 = 2.0 * VERT_SIGNS[i][ia];
                for ib in 0..2 {
                    let b = VERT_EDGES[j][ib];
                    let w = (sa2 * VERT_SIGNS[j][ib]) * metric[a][b];
                    for (c, col) in col.iter_mut().enumerate() {
                        for r in 0..3 {
                            col[r] += (w * edges[a][r]) * edges[b][c];
                        }
                    }
                }
            }
            let geo = -tension[e].max(0.0);
            for r in 0..3 {
                for c in 0..3 {
                    off[te[e]][3 * r + c] += if r == c { col[c][r] + geo } else { col[c][r] };
                }
            }
        }
    }
    // Translation changes nothing, so the rows sum to zero.
    let mut diag = vec![[0.0; 6]; g.bodies.len()];
    for (ed, b) in g.edges.iter().zip(&off) {
        let mut id = 0;
        for r in 0..3 {
            for c in r..3 {
                diag[ed[0]][id] -= b[3 * r + c];
                diag[ed[1]][id] -= b[3 * c + r];
                id += 1;
            }
        }
    }
    (diag, off)
}

fn unpack(h: &[f64; 6]) -> [f64; 9] {
    [h[0], h[1], h[2], h[1], h[3], h[4], h[2], h[4], h[5]]
}

/// A rod hinge's stiffness, unformed: its n vertices (three, a hinge
/// pair's four), the Jacobian (n×3n) of its curvature binormal (a pair's
/// two, off their shared edge), the weight there, and the row and weight of
/// the torsion term its vertices alone feel (`rodHingeWeight`,
/// `rodHingeTorsionRow`).
#[derive(Debug, Clone)]
struct Hinge {
    v: Vec<usize>,
    j: Vec<f64>,
    w: Vec<f64>,
    twist: Option<([f64; 9], f64)>,
}

fn hinges(m: &Model, d: &Data, fi: usize, s1: f64, s2: f64) -> Vec<Hinge> {
    let f = &m.flexes[fi];
    let b = &f.rod;
    if b[0] <= 0.0 {
        return Vec::new();
    }
    let sd = s2 * damping(f);
    let chain = rod::chain_weights(m, d, fi, s1 != 0.0, s2 != 0.0 && damping(f) != 0.0);
    let xpos = &d.flexvert_xpos[fi];
    let yielded = rod::loose_state(f, d, fi);
    let mut out = Vec::new();
    for (h, v) in hinge_verts(f).enumerate() {
        let hg = &b[1 + rod::HINGE * h..];
        if v.len() == 4 {
            let x = [0, 1, 2, 3].map(|i| xpos[v[i]]);
            let Some((j, w)) = rod::pair_metric(f, h, x, yielded, (s1, sd)) else {
                continue;
            };
            out.push(Hinge {
                v,
                j: j.to_vec(),
                w: w.to_vec(),
                twist: None,
            });
            continue;
        }
        let Some((kb, j)) = rod::hinge(xpos[v[0]], xpos[v[1]], xpos[v[2]]) else {
            continue;
        };
        let w: [f64; 9] = match &chain {
            Some((wk, wd)) => std::array::from_fn(|i| {
                (if s1 != 0.0 { s1 * wk[h][i] } else { 0.0 })
                    + (if sd != 0.0 { sd * wd[h][i] } else { 0.0 })
            }),
            None => {
                let (_, wk, wd) = rod::hinge_weights(kb, hg[4], rod::single_kb0(hg, yielded));
                std::array::from_fn(|i| s1 * wk[i] + sd * wd[i])
            }
        };
        let scale = (s1 + s2 * damping(f)) * 2.0 * hg[8];
        let (l0, l1) = (
            norm(sub(xpos[v[1]], xpos[v[0]])),
            norm(sub(xpos[v[2]], xpos[v[1]])),
        );
        let twist = (chain.is_some() && scale > 0.0 && l0 >= MINVAL && l1 >= MINVAL).then(|| {
            let (inv0, inv1) = (0.5 / l0, 0.5 / l1);
            let mut row = [0.0; 9];
            for c in 0..3 {
                row[c] = -kb[c] * inv0;
                row[3 + c] = kb[c] * (inv0 - inv1);
                row[6 + c] = kb[c] * inv1;
            }
            (row, scale)
        });
        out.push(Hinge {
            v,
            j: j.to_vec(),
            w: w.to_vec(),
            twist,
        });
    }
    out
}

/// `rodHingeStiffness`: that, formed over its vertices' coordinates
/// (3n×3n).
fn hinge_matrix(h: &Hinge) -> Vec<f64> {
    let n = h.v.len();
    let w = 3 * n;
    let mut wj = vec![0.0; n * w];
    for r in 0..n {
        for k in 0..n {
            for c in 0..w {
                wj[w * r + c] += h.j[w * k + c] * h.w[n * r + k];
            }
        }
    }
    let mut out = vec![0.0; w * w];
    for r in 0..n {
        for i in 0..w {
            for c in 0..w {
                out[w * i + c] += wj[w * r + c] * h.j[w * r + i];
            }
        }
    }
    if let Some((row, wt)) = &h.twist {
        for r in 0..9 {
            for c in 0..9 {
                out[9 * r + c] += wt * row[r] * row[c];
            }
        }
    }
    out
}

/// An interpolated volume's cells with stiffness: their nodes, and the
/// stiffness turned with each (`mjd_flexInterp_cacheKrot`).
fn turned_cells(f: &Flex, xpos: &[V3]) -> Vec<(Vec<usize>, Vec<f64>)> {
    cells(f)
        .map(|(c, nodes)| {
            let at = cell(f, c);
            let xc: Vec<V3> = nodes.iter().map(|&n| xpos[n]).collect();
            let q = cell_rotation(f.order, &xc, cell_dref(f, at[0], at[1], at[2]));
            let k = rotate_stiffness(&f.cell_stiffness[c], q, nodes.len());
            (nodes, k)
        })
        .collect()
}

/// `flexRotateElemK`: `Rᵀ·K·R` by 3×3 blocks, the lower ones the upper
/// ones' transposes.
fn rotate_stiffness(k: &[f64], quat: Q4, npe: usize) -> Vec<f64> {
    if quat == [1.0, 0.0, 0.0, 0.0] {
        return k.to_vec();
    }
    let de = 3 * npe;
    let r = quat_to_mat(quat);
    let mut out = vec![0.0; de * de];
    for a in 0..npe {
        for b in a..npe {
            let kab: [f64; 9] = std::array::from_fn(|x| k[(3 * a + x / 3) * de + 3 * b + x % 3]);
            let o = mtm3(&r, &mm3(&kab, &r));
            for x in 0..9 {
                out[(3 * a + x / 3) * de + 3 * b + x % 3] = o[x];
                if b > a {
                    out[(3 * b + x % 3) * de + 3 * a + x / 3] = o[x];
                }
            }
        }
    }
    out
}

/// `K` of the flexes the pattern holds, those asleep and their dofs' rows
/// left out (`mjd_flexStiff_assembleGenArena`).
pub fn assemble(
    m: &Model,
    d: &Data,
    p: &Pattern,
    asleep: &dyn Fn(usize) -> bool,
    awake: Option<&[bool]>,
) -> Csr {
    let mut k = p.rows.clone();
    k.val = vec![0.0; k.colind.len()];
    if let Some(a) = awake {
        for (n, a) in k.rownnz.iter_mut().zip(a) {
            if !a {
                *n = 0;
            }
        }
    }
    let eye = p
        .chain
        .iter()
        .map(|c| {
            c.len() == 3
                && (0..3).all(|r| {
                    (0..3).all(|x| d.cdof[c[0] + r][3 + x] == if r == x { 1.0 } else { 0.0 })
                })
        })
        .collect();
    let mut fill = Fill { d, p, k, eye };
    let (s1, s2) = scales(m);
    let held = |fi: usize| p.has[fi] && !asleep(fi);
    for (fi, f) in m.flexes.iter().enumerate() {
        let scale = s1 + s2 * damping(f);
        if !held(fi) || !active(f) || scale == 0.0 {
            continue;
        }
        let g = mesh(f);
        let xpos = points(m, d, fi);
        let slot: Vec<Option<usize>> = g
            .bodies
            .iter()
            .map(|&b| p.slot[m.bodies[b].weldid])
            .collect();
        if p.general {
            assemble_general(m, d, f, fi, &g, &xpos, &slot, (s1, s2, scale), &mut fill);
        } else {
            assemble_simple(m, d, f, fi, &g, &xpos, &slot, (s1, s2, scale), &mut fill);
        }
    }
    for (fi, f) in m.flexes.iter().enumerate() {
        let scale = -(s1 + s2 * damping(f));
        if held(fi) && interp_processed(f) && scale != 0.0 {
            assemble_interp(m, d, f, fi, scale, &mut fill);
        }
    }
    fill.k
}

/// `flexStiffAssembleSimple`'s values: a flex of free points, by its blocks
/// turned into their slides' axes.
#[allow(clippy::too_many_arguments)]
fn assemble_simple(
    m: &Model,
    d: &Data,
    f: &Flex,
    fi: usize,
    g: &Mesh,
    xpos: &[V3],
    slot: &[Option<usize>],
    (s1, s2, scale): (f64, f64, f64),
    fill: &mut Fill,
) {
    if rod_active(f) {
        for h in hinges(m, d, fi, s1, s2) {
            let k = hinge_matrix(&h);
            let n = h.v.len();
            for i in 0..n {
                let Some(si) = slot[h.v[i]] else { continue };
                for j in i..n {
                    let Some(sj) = slot[h.v[j]] else { continue };
                    let b: [f64; 9] =
                        std::array::from_fn(|x| k[3 * n * (3 * i + x / 3) + 3 * j + x % 3]);
                    let b = fill.turned(si, sj, &b);
                    fill.add(si, sj, &b, 1.0);
                    if j > i {
                        fill.add(sj, si, &transpose(&b), 1.0);
                    }
                }
            }
        }
        return;
    }
    if bends(f) {
        let grads = bend_grads(g, xpos);
        for t in 0..g.elem.len() / 3 {
            let a = g.edges.len() + 6 * t;
            let Some((patch, gr, mg)) = tri_bend(g, &grads, &f.bending[a..a + 6], t) else {
                continue;
            };
            // The upper triangle in the order of the slots, and its transpose.
            let mut act: Vec<(usize, usize)> = (0..patch.len())
                .filter_map(|i| slot[patch[i]].map(|s| (s, i)))
                .collect();
            act.sort_by_key(|x| x.0);
            for u in 0..act.len() {
                let (si, i) = act[u];
                for (v, &(sj, j)) in act.iter().enumerate().skip(u) {
                    let b = fill.turned(si, sj, &bend_block(&gr, &mg, i, j));
                    fill.add(si, sj, &b, scale);
                    if v > u {
                        fill.add(sj, si, &transpose(&b), scale);
                    }
                }
            }
        }
    }
    if stretches(f) {
        let (diag, off) = hessian(d, f, fi, g, xpos);
        for (v, h) in diag.iter().enumerate() {
            let Some(s) = slot[v] else { continue };
            let b = fill.turned(s, s, &unpack(h));
            fill.add(s, s, &b, scale);
        }
        for (ed, h) in g.edges.iter().zip(&off) {
            let (Some(a), Some(b)) = (slot[ed[0]], slot[ed[1]]) else {
                continue;
            };
            let x = fill.turned(a, b, h);
            fill.add(a, b, &x, scale);
            let x = fill.turned(b, a, &transpose(h));
            fill.add(b, a, &x, scale);
        }
    }
}

/// `flexStiff_valuesGeneral`: a flex by its blocks pulled back through its
/// points' Jacobians.
#[allow(clippy::too_many_arguments)]
fn assemble_general(
    m: &Model,
    d: &Data,
    f: &Flex,
    fi: usize,
    g: &Mesh,
    xpos: &[V3],
    slot: &[Option<usize>],
    (s1, s2, scale): (f64, f64, f64),
    fill: &mut Fill,
) {
    let p = fill.p;
    let jac = jacobians(m, d, g.bodies, xpos);
    let at = |v: usize| slot[v].map(|s| (&p.chain[s][..], &jac[v][..]));
    if rod_active(f) {
        for h in hinges(m, d, fi, s1, s2) {
            let k = hinge_matrix(&h);
            let n = h.v.len();
            for i in 0..n {
                let Some(a) = at(h.v[i]) else { continue };
                for j in 0..n {
                    let Some(b) = at(h.v[j]) else { continue };
                    let block: [f64; 9] =
                        std::array::from_fn(|x| k[3 * n * (3 * i + x / 3) + 3 * j + x % 3]);
                    fill.pull(a, b, &block);
                }
            }
        }
        return;
    }
    if bends(f) {
        let grads = bend_grads(g, xpos);
        for t in 0..g.elem.len() / 3 {
            let adr = g.edges.len() + 6 * t;
            let Some((patch, gr, mg)) = tri_bend(g, &grads, &f.bending[adr..adr + 6], t) else {
                continue;
            };
            for i in 0..patch.len() {
                let Some(a) = at(patch[i]) else { continue };
                for j in 0..patch.len() {
                    let Some(b) = at(patch[j]) else { continue };
                    fill.pull(a, b, &scale9(&bend_block(&gr, &mg, i, j), scale));
                }
            }
        }
    }
    if stretches(f) {
        let (diag, off) = hessian(d, f, fi, g, xpos);
        for (v, h) in diag.iter().enumerate() {
            if let Some(a) = at(v) {
                fill.pull(a, a, &scale9(&unpack(h), scale));
            }
        }
        for (ed, h) in g.edges.iter().zip(&off) {
            let (Some(a), Some(b)) = (at(ed[0]), at(ed[1])) else {
                continue;
            };
            fill.pull(a, b, &scale9(h, scale));
            fill.pull(b, a, &scale9(&transpose(h), scale));
        }
    }
}

/// Each point's Jacobian by its chain's dofs, ascending (`mj_jacSparse`).
fn jacobians(m: &Model, d: &Data, bodies: &[usize], xpos: &[V3]) -> Vec<Vec<V3>> {
    (bodies.iter().zip(xpos))
        .map(|(&b, &x)| {
            let mut c = columns(m, d, b, x);
            c.sort_by_key(|x| x.0);
            c.into_iter().map(|x| x.1).collect()
        })
        .collect()
}

/// An interpolated volume's cells (`flexScatterInterpElemSimple`,
/// `flexScatterInterpElemGen`); their stiffness has the opposite sign.
fn assemble_interp(m: &Model, d: &Data, f: &Flex, fi: usize, scale: f64, fill: &mut Fill) {
    let p = fill.p;
    let xpos = node_xpos(m, d, fi);
    let jac = if p.general {
        jacobians(m, d, &f.nodebody, &xpos)
    } else {
        Vec::new()
    };
    for (nodes, kr) in turned_cells(f, &xpos) {
        let npe = nodes.len();
        let de = 3 * npe;
        let slot: Vec<Option<usize>> = nodes
            .iter()
            .map(|&n| p.slot[m.bodies[f.nodebody[n]].weldid])
            .collect();
        let eye = slot.iter().flatten().all(|&s| fill.eye[s]);
        for i in 0..npe {
            let Some(si) = slot[i] else { continue };
            if p.general {
                // By rows of the node's dofs, all the other nodes to each.
                let ji = &jac[nodes[i]];
                let t: Vec<(usize, Vec<V3>)> = (0..npe)
                    .filter_map(|j| {
                        let sj = slot[j]?;
                        let b: [f64; 9] = std::array::from_fn(|x| {
                            scale * kr[(3 * i + x / 3) * de + 3 * j + x % 3]
                        });
                        let t = jac[nodes[j]].iter().map(|x| {
                            std::array::from_fn(|r| {
                                b[3 * r] * x[0] + b[3 * r + 1] * x[1] + b[3 * r + 2] * x[2]
                            })
                        });
                        Some((sj, t.collect()))
                    })
                    .collect();
                for (&row, g) in p.chain[si].iter().zip(ji) {
                    let (a, n) = (fill.k.rowadr[row], fill.k.rownnz[row]);
                    if n == 0 {
                        continue;
                    }
                    for (sj, t) in &t {
                        for (c, t) in p.chain[*sj].iter().zip(t) {
                            let pos = fill.k.colind[a..a + n].binary_search(c).unwrap();
                            fill.k.val[a + pos] += g[0] * t[0] + g[1] * t[1] + g[2] * t[2];
                        }
                    }
                }
                continue;
            }
            for j in 0..npe {
                let Some(sj) = slot[j] else { continue };
                let mut b: [f64; 9] =
                    std::array::from_fn(|x| scale * kr[(3 * i + x / 3) * de + 3 * j + x % 3]);
                if !eye {
                    let jac = |s: usize| -> M3 {
                        let a = p.chain[s][0];
                        std::array::from_fn(|x| d.cdof[a + x % 3][3 + x / 3])
                    };
                    b = mtm3(&jac(si), &mm3(&b, &jac(sj)));
                }
                fill.add(si, sj, &b, 1.0);
            }
        }
    }
}

/// A flex's stiffness as an operator (`mjd_flexBend_mulRange`,
/// `mjd_flexStretch_mulRange`, `mjd_flexInterp_mulRange`), everything that
/// depends on the state worked out.
#[derive(Debug, Clone)]
pub struct Op {
    /// Each point's dofs and their columns of its Jacobian.
    at: Vec<Vec<(usize, V3)>>,
    /// Points whose force is zero are passed over in scattering it.
    skip_zero: bool,
    terms: Vec<Term>,
}

#[derive(Debug, Clone)]
enum Term {
    /// Edges with a dihedral angle, its gradient over the four points, and
    /// the triangles' matrices.
    Bend {
        edges: Vec<Option<([usize; 4], [V3; 4])>>,
        tris: Vec<([usize; 3], [f64; 6])>,
        scale: f64,
    },
    Stretch {
        edges: Vec<[usize; 2]>,
        diag: Vec<[f64; 6]>,
        off: Vec<[f64; 9]>,
        scale: f64,
    },
    Rod(Vec<Hinge>),
    /// Cells' nodes and scaled stiffness; `slides`: every node is fixed or
    /// slides along three axes.
    Interp {
        cells: Vec<(Vec<usize>, Vec<f64>)>,
        slides: bool,
    },
}

/// The operator `(s1 + s2·damping)·K` of a flex, if it has one. (An
/// interpolated volume's stiffness has the opposite sign, so do its scales.)
pub fn operator(m: &Model, d: &Data, fi: usize, s1: f64, s2: f64) -> Option<Op> {
    let f = &m.flexes[fi];
    let scale = s1 + s2 * damping(f);
    let mut terms = Vec::new();
    let g = mesh(f);
    let xpos = points(m, d, fi);
    if interp_processed(f) {
        if scale == 0.0 {
            return None;
        }
        let slides = f.nodebody.iter().all(|&b| {
            let w = m.bodies[b].weldid;
            m.bodies[w].dofnum == 0 || (m.body_simple[w] == 2 && m.bodies[w].dofnum == 3)
        });
        let cells = turned_cells(f, &xpos)
            .into_iter()
            .map(|(n, k)| {
                (
                    n,
                    k.into_iter()
                        .map(|x| if scale != 1.0 { scale * x } else { x })
                        .collect(),
                )
            })
            .collect();
        terms.push(Term::Interp { cells, slides });
    } else if rod_active(f) {
        terms.push(Term::Rod(hinges(m, d, fi, s1, s2)));
    } else if scale != 0.0 {
        if bends(f) {
            let edges = bend_grads(&g, &xpos)
                .into_iter()
                .enumerate()
                .map(|(e, x)| {
                    x.map(|x| {
                        let (ed, fl) = (g.edges[e], g.flaps[e]);
                        ([ed[0], ed[1], fl[0] as usize, fl[1] as usize], x)
                    })
                })
                .collect();
            let tris = (0..g.elem.len() / 3)
                .map(|t| {
                    let a = g.edges.len() + 6 * t;
                    (
                        [
                            g.elemedge[3 * t],
                            g.elemedge[3 * t + 1],
                            g.elemedge[3 * t + 2],
                        ],
                        std::array::from_fn(|i| f.bending[a + i]),
                    )
                })
                .collect();
            terms.push(Term::Bend { edges, tris, scale });
        }
        if stretches(f) {
            let (diag, off) = hessian(d, f, fi, &g, &xpos);
            terms.push(Term::Stretch {
                edges: g.edges.to_vec(),
                diag,
                off,
                scale,
            });
        }
    }
    if terms.is_empty() {
        return None;
    }
    let mut at: Vec<Vec<(usize, V3)>> = (g.bodies.iter().zip(&xpos))
        .map(|(&b, &x)| columns(m, d, b, x))
        .collect();
    if interp_processed(f) {
        // (Sparse Jacobians there: ascending dofs.)
        at.iter_mut().for_each(|c| c.sort_by_key(|x| x.0));
    }
    Some(Op {
        at,
        skip_zero: f.cage.is_some(),
        terms,
    })
}

impl Op {
    /// `mj_flexGather`: a generalized vector at each point.
    fn gather(&self, vec: &[f64]) -> Vec<V3> {
        self.at
            .iter()
            .map(|c| {
                let mut r = [0.0; 3];
                for (k, col) in c {
                    for x in 0..3 {
                        r[x] += col[x] * vec[*k];
                    }
                }
                r
            })
            .collect()
    }

    /// `mj_flexScatter`: forces on the points as generalized ones.
    fn scatter(&self, res: &mut [f64], frc: &[V3], scale: f64) {
        for (c, f) in self.at.iter().zip(frc) {
            if self.skip_zero && *f == [0.0; 3] {
                continue;
            }
            for (k, col) in c {
                res[*k] += scale * dot(*col, *f);
            }
        }
    }

    /// `res += K·vec`.
    pub fn mul(&self, res: &mut [f64], vec: &[f64]) {
        self.mul_terms(res, vec, |_| true);
    }

    /// Of the bending alone (`mjd_flexBend_mul`).
    pub fn mul_bend(&self, res: &mut [f64], vec: &[f64]) {
        self.mul_terms(res, vec, |t| matches!(t, Term::Bend { .. }));
    }

    /// Of the rest (`mjd_flexStretch_mul`).
    pub fn mul_stretch(&self, res: &mut [f64], vec: &[f64]) {
        self.mul_terms(res, vec, |t| !matches!(t, Term::Bend { .. }));
    }

    fn mul_terms(&self, res: &mut [f64], vec: &[f64], take: impl Fn(&Term) -> bool) {
        for t in self.terms.iter().filter(|t| take(t)) {
            let w = self.gather(vec);
            let mut out = vec![[0.0; 3]; w.len()];
            match t {
                Term::Bend { edges, tris, scale } => {
                    let rate: Vec<f64> = edges
                        .iter()
                        .map(|e| {
                            let mut gv = 0.0;
                            if let Some((v, g)) = e {
                                for i in 0..4 {
                                    gv += dot(g[i], w[v[i]]);
                                }
                            }
                            gv
                        })
                        .collect();
                    let mut tau = vec![0.0; edges.len()];
                    for ([e0, e1, e2], mt) in tris {
                        let (q0, q1, q2) = (rate[*e0], rate[*e1], rate[*e2]);
                        tau[*e0] += mt[0] * q0 + mt[1] * q1 + mt[2] * q2;
                        tau[*e1] += mt[1] * q0 + mt[3] * q1 + mt[4] * q2;
                        tau[*e2] += mt[2] * q0 + mt[4] * q1 + mt[5] * q2;
                    }
                    for (e, te) in edges.iter().zip(tau).filter(|x| x.1 != 0.0) {
                        let Some((v, g)) = e else { continue };
                        for i in 0..4 {
                            out[v[i]] = add_scl(out[v[i]], g[i], te);
                        }
                    }
                    self.scatter(res, &out, *scale);
                }
                Term::Stretch {
                    edges,
                    diag,
                    off,
                    scale,
                } => {
                    mul_blocks(edges, diag, off, &mut out, &w, *scale);
                    self.scatter(res, &out, 1.0);
                }
                Term::Rod(hinges) => {
                    for h in hinges {
                        let n = h.v.len();
                        let mut u = [0.0; 4];
                        for r in 0..n {
                            for i in 0..n {
                                let a = 3 * n * r + 3 * i;
                                u[r] += dot([h.j[a], h.j[a + 1], h.j[a + 2]], w[h.v[i]]);
                            }
                        }
                        let mut wu = [0.0; 4];
                        for r in 0..n {
                            wu[r] = mj_dot(&h.w[n * r..], &u, n);
                        }
                        for i in 0..n {
                            for c in 0..3 {
                                let mut s = 0.0;
                                for r in 0..n {
                                    s += h.j[3 * n * r + 3 * i + c] * wu[r];
                                }
                                out[h.v[i]][c] += s;
                            }
                        }
                        if let Some((row, wt)) = &h.twist {
                            let mut s = 0.0;
                            for i in 0..3 {
                                s += dot([row[3 * i], row[3 * i + 1], row[3 * i + 2]], w[h.v[i]]);
                            }
                            s *= wt;
                            for i in 0..3 {
                                let g = [row[3 * i], row[3 * i + 1], row[3 * i + 2]];
                                out[h.v[i]] = add_scl(out[h.v[i]], g, s);
                            }
                        }
                    }
                    self.scatter(res, &out, 1.0);
                }
                Term::Interp { cells, slides } => {
                    for (nodes, k) in cells {
                        self.mul_cell(res, &w, nodes, k, *slides);
                    }
                }
            }
        }
    }

    /// One cell's `Jᵀ·K·J·vec`. Not through free points alone, MuJoCo takes the
    /// products whole and the dofs row by row (`addJTBJMulSparse`).
    fn mul_cell(&self, res: &mut [f64], w: &[V3], nodes: &[usize], k: &[f64], slides: bool) {
        let de = 3 * nodes.len();
        let v: Vec<f64> = nodes.iter().flat_map(|&n| w[n]).collect();
        for (a, &n) in nodes.iter().enumerate() {
            if self.at[n].is_empty() {
                continue;
            }
            let row = |r: usize| &k[(3 * a + r) * de..(3 * a + r + 1) * de];
            if slides {
                let f: V3 = std::array::from_fn(|r| {
                    let mut s = 0.0;
                    for (k, v) in row(r).iter().zip(&v) {
                        s += k * v;
                    }
                    s
                });
                for (k, col) in &self.at[n] {
                    res[*k] += dot(*col, f);
                }
                continue;
            }
            for r in 0..3 {
                let f = mj_dot(row(r), &v, de);
                for (k, col) in &self.at[n] {
                    res[*k] += col[r] * f;
                }
            }
        }
    }

    /// The same over an island's dofs, if its first point that moves is there.
    pub fn restrict(&self, local: &[usize]) -> Option<Op> {
        let first = self.at.iter().flatten().next()?;
        if local[first.0] == usize::MAX {
            return None;
        }
        let mut op = self.clone();
        for c in op.at.iter_mut().flatten() {
            c.0 = local[c.0];
        }
        Some(op)
    }

    /// A dof it moves.
    pub fn dof(&self) -> Option<usize> {
        self.at.iter().flatten().next().map(|x| x.0)
    }
}
