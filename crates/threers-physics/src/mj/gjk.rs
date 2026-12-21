//! MuJoCo's native convex collider, as `engine_collision_gjk.c` and the
//! CCD half of `engine_collision_convex.c` write it: support functions
//! per geom type (meshes searched or hill-climbed, warm-started from the
//! last vertex), GJK with the Montanari sub-distance algorithm, EPA on a
//! polytope seeded from GJK's simplex, and the face and edge clipping
//! (`mjc_multicontact`) that recovers several contacts between flat
//! faces, cylinder caps and capsule axes.

use super::math::*;
use super::mesh::MeshData;
use super::model::GeomType;

const MAX_LIMIT: f64 = f64::MAX;
const MINVAL2: f64 = MINVAL * MINVAL;
const MAXVAL: f64 = 1e10;
const MINDIST2: f64 = MINVAL2;
const MINDIST3: f64 = MINVAL2;
const MINDIST4: f64 = MINVAL2;
const MINEPATOL: f64 = MINVAL;
const MINEPATOL2: f64 = MINEPATOL * MINEPATOL;
/// Relative squared tolerance for coincident clipped endpoints.
const CLIPTOL2: f64 = 1e-24;
/// EPA's iteration cap (`mjEPA_MAXITER`).
const EPA_MAXITER: usize = 1000;
/// Two faces whose normals are this aligned are parallel (~5.1 degrees).
const FACE_TOL: f64 = 0.996;
/// An edge this aligned lies along a face (~5.1 degrees).
const EDGE_TOL: f64 = 0.0888;
/// MuJoCo's cap on contacts between one pair (`mjMAXCONPAIR`).
pub const MAXCONPAIR: usize = 50;
/// Meshes with fewer vertices are searched, not climbed.
const HILLCLIMB_MIN: usize = 10;

/// How a [`Obj`] finds its farthest point.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Point,
    Line,
    Sphere,
    Capsule,
    Ellipsoid,
    Cylinder,
    Box,
    Mesh,
    Hillclimb,
    Prism,
    /// A flex element's vertices (or one vertex), swollen by its radius.
    Flex,
    /// A plane: no support function.
    None,
}

/// A convex object for the collider (`mjCCDObj`).
#[derive(Clone)]
pub struct Obj<'a> {
    pub ty: GeomType,
    kind: Kind,
    /// A geom, whose margin the collider adds itself (`hasShapeMargin`);
    /// a flex element's support has its margin already.
    shape: bool,
    pub margin: f64,
    pub size: [f64; 4],
    pub pos: V3,
    pub mat: M3,
    /// The last support vertex (box corner, cylinder cap, prism or mesh
    /// vertex), -1 for none.
    pub vertindex: i32,
    /// The last hill-climbing vertex (hull index), -1 for none.
    pub meshindex: i32,
    pub mesh: Option<&'a MeshData>,
    /// A height-field cell's prism in the field's frame: three bottom,
    /// three top vertices; its id, -1 for none; and the field's grid.
    pub prism: [V3; 6],
    pub prism_id: i32,
    pub hfield_nrow: usize,
    pub hfield_ncol: usize,
    pub hfield_data: Option<&'a [f32]>,
    /// The support vertices GJK or EPA ended on (`suppvert`, `suppind`).
    pub supp: [V3; 4],
    pub suppind: [i32; 4],
    pub nsupp: usize,
    /// A flex element's (or vertex's) points and the flex's radius.
    pub flex_pts: Vec<V3>,
    pub flex_radius: f64,
}

/// `isIdentityMat3`.
fn is_identity(mat: &M3) -> bool {
    mat[0] == 1.0
        && mat[4] == 1.0
        && mat[8] == 1.0
        && mat[1] == 0.0
        && mat[2] == 0.0
        && mat[3] == 0.0
        && mat[5] == 0.0
        && mat[6] == 0.0
        && mat[7] == 0.0
}

impl<'a> Obj<'a> {
    /// `mjc_initCCDObj` for a geom.
    pub fn new(
        ty: GeomType,
        size: V3,
        pos: V3,
        mat: M3,
        margin: f64,
        mesh: Option<&'a MeshData>,
    ) -> Self {
        let kind = match ty {
            GeomType::Sphere => Kind::Sphere,
            GeomType::Capsule => Kind::Capsule,
            GeomType::Ellipsoid => Kind::Ellipsoid,
            GeomType::Cylinder => Kind::Cylinder,
            GeomType::Box => Kind::Box,
            GeomType::Mesh | GeomType::Sdf => match mesh {
                Some(m) if m.graph.is_some() && m.vert.len() >= HILLCLIMB_MIN => Kind::Hillclimb,
                _ => Kind::Mesh,
            },
            GeomType::HField => Kind::Prism,
            GeomType::Plane => Kind::None,
        };
        Self {
            ty,
            kind,
            shape: true,
            margin,
            size: [size[0], size[1], size[2], 0.0],
            pos,
            mat,
            vertindex: -1,
            meshindex: -1,
            mesh,
            prism: [[0.0; 3]; 6],
            prism_id: -1,
            hfield_nrow: 0,
            hfield_ncol: 0,
            hfield_data: None,
            supp: [[0.0; 3]; 4],
            suppind: [0; 4],
            nsupp: 0,
            flex_pts: Vec::new(),
            flex_radius: 0.0,
        }
    }

    /// A flex element or vertex (`mjc_initCCDObj` without a geom, then
    /// `mjc_setCCDObjFlex`): its centre the element's box centre or the
    /// vertex.
    pub fn flex(pts: Vec<V3>, center: V3, radius: f64, margin: f64) -> Self {
        Self {
            // Not a geom: neither rounded nor discrete to the collider.
            ty: GeomType::Plane,
            kind: Kind::Flex,
            shape: false,
            margin,
            size: [0.0; 4],
            pos: center,
            mat: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            vertindex: -1,
            meshindex: -1,
            mesh: None,
            prism: [[0.0; 3]; 6],
            prism_id: -1,
            hfield_nrow: 0,
            hfield_ncol: 0,
            hfield_data: None,
            supp: [[0.0; 3]; 4],
            suppind: [0; 4],
            nsupp: 0,
            flex_pts: pts,
            flex_radius: radius,
        }
    }

    /// Whether this is a plane geom (a flex object carries the plane type
    /// as a placeholder).
    fn is_plane(&self) -> bool {
        self.ty == GeomType::Plane && self.kind != Kind::Flex
    }

    /// Whether this is a geom, which can carry a margin of its own.
    pub fn is_geom(&self) -> bool {
        self.shape
    }

    /// Whether this is a height-field prism (`prism_id >= 0`).
    pub fn is_prism(&self) -> bool {
        self.ty == GeomType::HField && self.prism_id >= 0
    }

    /// A sphere shrunk to its centre, a capsule to its axis: their radius
    /// is the caller's to add back.
    pub fn shrink(&mut self) {
        match self.kind {
            Kind::Sphere => self.kind = Kind::Point,
            Kind::Capsule => self.kind = Kind::Line,
            _ => {}
        }
    }

    /// `mjc_center`.
    pub fn center(&self) -> V3 {
        if self.ty == GeomType::HField {
            let mut lcen = [0.0; 3];
            for p in &self.prism {
                lcen = add(lcen, *p);
            }
            lcen = scl(lcen, 1.0 / 6.0);
            if is_identity(&self.mat) {
                return add(lcen, self.pos);
            }
            return add(mat_vec(&self.mat, lcen), self.pos);
        }
        self.pos
    }

    /// `meshOutlineSupport`: a support vertex interior to a polygon merged
    /// from nearly coplanar faces is not part of the polygonal geometry;
    /// the polygon's outline vertex farthest along `local_dir` replaces it.
    fn mesh_outline_support(&self, local_dir: V3, vertid: usize) -> usize {
        let mesh = self.mesh.expect("mesh geom without mesh");
        if mesh.polyvert.is_empty() || mesh.polymap[vertid].len() != 1 {
            return vertid;
        }
        let outline = &mesh.polyvert[mesh.polymap[vertid][0]];
        let mut best = vertid;
        let mut max = -(f32::MAX as f64);
        for &o in outline {
            if o == vertid {
                return vertid;
            }
            let vdot = dot3f(local_dir, mesh.vert[o]);
            if vdot > max {
                max = vdot;
                best = o;
            }
        }
        best
    }

    /// The object's farthest point along unit `dir`, without margin.
    pub fn support(&mut self, dir: V3) -> V3 {
        let (mat, pos) = (&self.mat, self.pos);
        match self.kind {
            Kind::Point | Kind::None => pos,
            Kind::Line => {
                let d = mat[2] * dir[0] + mat[5] * dir[1] + mat[8] * dir[2];
                let s = if d >= 0.0 {
                    self.size[1]
                } else {
                    -self.size[1]
                };
                [
                    mat[2] * s + pos[0],
                    mat[5] * s + pos[1],
                    mat[8] * s + pos[2],
                ]
            }
            Kind::Sphere => {
                let r = self.size[0];
                [
                    r * dir[0] + pos[0],
                    r * dir[1] + pos[1],
                    r * dir[2] + pos[2],
                ]
            }
            Kind::Capsule => {
                let l = mat_t_vec(mat, dir);
                let r = self.size[0];
                let mut s = [l[0] * r, l[1] * r, l[2] * r];
                s[2] += if l[2] >= 0.0 {
                    self.size[1]
                } else {
                    -self.size[1]
                };
                add(mat_vec(mat, s), pos)
            }
            Kind::Ellipsoid => {
                let l = mat_t_vec(mat, dir);
                let sz = self.size;
                let mut s = [l[0] * sz[0], l[1] * sz[1], l[2] * sz[2]];
                let n2 = s[0] * s[0] + s[1] * s[1] + s[2] * s[2];
                if n2 < MINVAL2 {
                    return [
                        mat[0] * sz[0] + pos[0],
                        mat[3] * sz[0] + pos[1],
                        mat[6] * sz[0] + pos[2],
                    ];
                }
                let inv = 1.0 / n2.sqrt();
                for k in 0..3 {
                    s[k] *= inv * sz[k];
                }
                add(mat_vec(mat, s), pos)
            }
            Kind::Cylinder => {
                let l = mat_t_vec(mat, dir);
                let n2 = l[0] * l[0] + l[1] * l[1];
                let sc = if n2 >= MINVAL2 {
                    self.size[0] / n2.sqrt()
                } else {
                    0.0
                };
                let s = [
                    sc * l[0],
                    sc * l[1],
                    if l[2] >= 0.0 {
                        self.size[1]
                    } else {
                        -self.size[1]
                    },
                ];
                // Which cap the support is on.
                self.vertindex = if l[2] >= 0.0 { 0 } else { 1 };
                add(mat_vec(mat, s), pos)
            }
            Kind::Box => {
                let l = mat_t_vec(mat, dir);
                let sz = self.size;
                let s = [
                    if l[0] >= 0.0 { sz[0] } else { -sz[0] },
                    if l[1] >= 0.0 { sz[1] } else { -sz[1] },
                    if l[2] >= 0.0 { sz[2] } else { -sz[2] },
                ];
                self.vertindex =
                    (s[0] > 0.0) as i32 | ((s[1] > 0.0) as i32) << 1 | ((s[2] > 0.0) as i32) << 2;
                add(mat_vec(mat, s), pos)
            }
            Kind::Mesh => {
                let mesh = self.mesh.expect("mesh geom without mesh");
                let verts = &mesh.vert;
                let l = mat_t_vec(mat, dir);
                let mut max = -(f32::MAX as f64);
                let mut imax = 0usize;
                if self.vertindex >= 0 {
                    imax = self.vertindex as usize;
                    max = dot3f(l, verts[imax]);
                }
                for (i, v) in verts.iter().enumerate() {
                    let d = dot3f(l, *v);
                    if d > max {
                        max = d;
                        imax = i;
                    }
                }
                let imax = self.mesh_outline_support(l, imax);
                self.vertindex = imax as i32;
                add(mat_vec(&self.mat, verts[imax].map(f64::from)), pos)
            }
            Kind::Hillclimb => {
                let mesh = self.mesh.expect("mesh geom without mesh");
                let g = mesh.graph.as_ref().unwrap();
                let verts = &mesh.vert;
                let l = mat_t_vec(mat, dir);
                // The direction's cell in the 3x3x3 grid of seeds.
                let c = |x: f64| ((x > 0.4) as i32 - (x < -0.4) as i32 + 1) as usize;
                let grid = mesh.extrema[c(l[0]) * 9 + c(l[1]) * 3 + c(l[2])];
                // Warm start: the better of the cached vertex and the seed.
                let mut imax = if self.meshindex >= 0 {
                    self.meshindex as usize
                } else {
                    grid
                };
                let mut max = dot3f(l, verts[g.vert_globalid[imax]]);
                if grid != imax {
                    let seed = dot3f(l, verts[g.vert_globalid[grid]]);
                    if seed > max {
                        max = seed;
                        imax = grid;
                    }
                }
                loop {
                    let prev = imax;
                    let mut i = g.vert_edgeadr[prev];
                    while g.edge_localid[i] >= 0 {
                        let sub = g.edge_localid[i] as usize;
                        let d = dot3f(l, verts[g.vert_globalid[sub]]);
                        if d > max {
                            max = d;
                            imax = sub;
                        }
                        i += 1;
                    }
                    if imax == prev {
                        break;
                    }
                }
                self.meshindex = imax as i32;
                let global = self.mesh_outline_support(l, g.vert_globalid[imax]);
                self.vertindex = global as i32;
                add(mat_vec(&self.mat, verts[global].map(f64::from)), pos)
            }
            Kind::Flex => {
                // `mjc_flexSupport`: the farthest vertex, then the radius
                // and half the margin along `dir`.
                let p = &self.flex_pts;
                let mut res = p[0];
                if p.len() > 1 {
                    let mut best = dot(res, dir);
                    for v in &p[1..] {
                        let d = dot(*v, dir);
                        if d > best {
                            best = d;
                            res = *v;
                        }
                    }
                }
                add_scl(res, dir, self.flex_radius + self.margin / 2.0)
            }
            Kind::Prism => {
                // `mjc_prismSupportIdentity` when the field's frame is the
                // world's, `mjc_prismSupport` otherwise.
                let identity = is_identity(mat);
                let l = if identity { dir } else { mat_t_vec(mat, dir) };
                let istart = if l[2] < 0.0 { 0 } else { 3 };
                let mut ibest = istart;
                let mut best = dot(self.prism[istart], l);
                for i in 1..3 {
                    let t = dot(self.prism[istart + i], l);
                    if t > best {
                        ibest = istart + i;
                        best = t;
                    }
                }
                self.vertindex = ibest as i32;
                if identity {
                    add(self.prism[ibest], pos)
                } else {
                    add(mat_vec(mat, self.prism[ibest]), pos)
                }
            }
        }
    }
}

impl Obj<'_> {
    /// `mjccd_support`, the support function MuJoCo gives libccd: unlike
    /// [`Obj::support`] a zero component of the direction takes the middle
    /// of a box or cylinder, and half the margin is added in.
    pub fn ccd_support(&mut self, dir: V3) -> V3 {
        if self.kind == Kind::Flex {
            return self.support(dir);
        }
        if self.ty == GeomType::HField {
            return add_scl(self.support(dir), dir, self.margin / 2.0);
        }
        let sign = |x: f64| (x > 0.0) as i32 as f64 - (x < 0.0) as i32 as f64;
        let l = mat_t_vec(&self.mat, dir);
        let size = self.size;
        let mut res = match self.ty {
            GeomType::Sphere => scl(l, size[0]),
            GeomType::Capsule => {
                let mut r = scl(l, size[0]);
                r[2] += sign(l[2]) * size[1];
                r
            }
            GeomType::Ellipsoid => {
                let mut r = [l[0] * size[0], l[1] * size[1], l[2] * size[2]];
                normalize(&mut r);
                [r[0] * size[0], r[1] * size[1], r[2] * size[2]]
            }
            GeomType::Cylinder => {
                let n = (l[0] * l[0] + l[1] * l[1]).sqrt();
                let z = sign(l[2]) * size[1];
                if n > MINVAL {
                    [l[0] / n * size[0], l[1] / n * size[0], z]
                } else {
                    [0.0, 0.0, z]
                }
            }
            GeomType::Box => [
                sign(l[0]) * size[0],
                sign(l[1]) * size[1],
                sign(l[2]) * size[2],
            ],
            GeomType::Mesh | GeomType::Sdf => {
                let mesh = self.mesh.expect("mesh geom without mesh");
                let verts = &mesh.vert;
                let best = if self.kind == Kind::Hillclimb {
                    // Hill climbing from the first hull vertex or the last
                    // one found, moving within a neighbourhood as it reads it.
                    let g = mesh.graph.as_ref().unwrap();
                    let mut best = self.meshindex.max(0) as usize;
                    let mut max = dot3f(l, verts[g.vert_globalid[best]]);
                    loop {
                        let mut change = false;
                        let mut i = g.vert_edgeadr[best];
                        while g.edge_localid[i] >= 0 {
                            let next = g.edge_localid[i] as usize;
                            let d = dot3f(l, verts[g.vert_globalid[next]]);
                            if d > max {
                                max = d;
                                best = next;
                                change = true;
                            }
                            i += 1;
                        }
                        if !change {
                            break;
                        }
                    }
                    self.meshindex = best as i32;
                    g.vert_globalid[best]
                } else {
                    let (mut best, mut max) = (0, -1e10);
                    for (i, v) in verts.iter().enumerate() {
                        let d = dot3f(l, *v);
                        if d > max {
                            max = d;
                            best = i;
                        }
                    }
                    self.meshindex = best as i32;
                    best
                };
                verts[self.mesh_outline_support(l, best)].map(f64::from)
            }
            GeomType::Plane | GeomType::HField => return self.pos,
        };
        for k in 0..3 {
            res[k] += l[k] * self.margin / 2.0;
        }
        add(mat_vec(&self.mat, res), self.pos)
    }
}

fn dot3f(a: V3, b: [f32; 3]) -> f64 {
    a[0] * b[0] as f64 + a[1] * b[1] as f64 + a[2] * b[2] as f64
}

fn det3(v1: V3, v2: V3, v3: V3) -> f64 {
    v1[0] * (v2[1] * v3[2] - v2[2] * v3[1])
        + v1[1] * (v2[2] * v3[0] - v2[0] * v3[2])
        + v1[2] * (v2[0] * v3[1] - v2[1] * v3[0])
}

/// A point of the Minkowski difference and the points it came from.
#[derive(Debug, Clone, Copy, Default)]
struct Vertex {
    vert: V3,
    vert1: V3,
    vert2: V3,
    index1: i32,
    index2: i32,
}

/// How an EPA run ended (`mjEPAStatus`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EpaStatus {
    NoContact,
    Success,
    P2NonConvex,
    P3BadNormal,
    P3InvalidV4,
    P3InvalidV5,
    P3MissingOrigin,
    P3OriginOnFace,
    P4MissingOrigin,
}

/// What the collider found (`mjCCDStatus`).
pub struct Status {
    pub separated: bool,
    /// The distance between each pair of witness points.
    pub dist: [f64; MAXCONPAIR],
    pub x1: [V3; MAXCONPAIR],
    pub x2: [V3; MAXCONPAIR],
    /// The contact normal, from the first object to the second.
    pub normal: V3,
    pub nx: usize,
    max_iterations: usize,
    tolerance: f64,
    max_contacts: usize,
    dist_cutoff: f64,
    gjk_iterations: usize,
    pub epa_status: EpaStatus,
}

/// How hard the collider looks (`mjCCDConfig`).
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub max_iterations: usize,
    pub tolerance: f64,
    pub max_contacts: usize,
    pub dist_cutoff: f64,
}

/// `discreteGeom`: a shape with finitely many support points, or one
/// `mjc_hausdorff`: a lower bound on the directed Hausdorff distance from
/// `o1` to `o2`, two compact convex shapes — the most `o1`'s support
/// reaches past `o2`'s over directions, climbed from `o2`'s six axes on the
/// sphere; positive, `o1` is not inside `o2`.
pub fn hausdorff(
    o1: &mut Obj,
    o2: &mut Obj,
    nitermax: usize,
    stepsize: f64,
    tolerance: f64,
) -> f64 {
    let mut x = [[0.0; 3]; 6];
    for (s, xs) in x.iter_mut().enumerate() {
        let (axis, sgn) = (s / 2, if s % 2 == 1 { -1.0 } else { 1.0 });
        *xs = [
            sgn * o2.mat[axis],
            sgn * o2.mat[3 + axis],
            sgn * o2.mat[6 + axis],
        ];
    }
    let mut best_x = x;
    let mut best_grad = [[0.0; 3]; 6];
    let mut best_val = [-1e10; 6];
    let mut step = [stepsize; 6];
    let mut active = [true; 6];
    let norm3 = |v: V3| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    for k in 0..nitermax {
        let mut any = false;
        for s in 0..6 {
            if !active[s] {
                continue;
            }
            let (v1, v2) = (o1.support(x[s]), o2.support(x[s]));
            let vert = [v1[0] - v2[0], v1[1] - v2[1], v1[2] - v2[2]];
            let val = vert[0] * x[s][0] + vert[1] * x[s][1] + vert[2] * x[s][2];
            // The gradient along the sphere.
            let sx = [x[s][0] * val, x[s][1] * val, x[s][2] * val];
            let grad = [vert[0] - sx[0], vert[1] - sx[1], vert[2] - sx[2]];
            let gn = norm3(grad);
            if k == 0 || val > best_val[s] {
                best_val[s] = val;
                best_x[s] = x[s];
                if gn <= MINVAL || gn <= tolerance * val.abs() {
                    active[s] = false;
                    continue;
                }
                let inv = 1.0 / gn;
                best_grad[s] = [grad[0] * inv, grad[1] * inv, grad[2] * inv];
            } else {
                // Past a ridge: half the step, the gradients averaged.
                step[s] /= 2.0;
                if step[s] < tolerance {
                    active[s] = false;
                    continue;
                }
                if gn > MINVAL {
                    let inv = 1.0 / gn;
                    for c in 0..3 {
                        best_grad[s][c] += grad[c] * inv;
                    }
                }
                let b = best_x[s];
                let g = best_grad[s];
                let proj = g[0] * b[0] + g[1] * b[1] + g[2] * b[2];
                for c in 0..3 {
                    best_grad[s][c] += b[c] * -proj;
                }
                let an = norm3(best_grad[s]);
                if an <= tolerance {
                    active[s] = false;
                    continue;
                }
                let inv = 1.0 / an;
                best_grad[s] = best_grad[s].map(|c| c * inv);
            }
            x[s] = best_x[s];
            for c in 0..3 {
                x[s][c] += best_grad[s][c] * step[s];
            }
            normalize(&mut x[s]);
            any = true;
        }
        if !any {
            break;
        }
    }
    let mut max = best_val[0];
    for v in &best_val[1..] {
        if *v > max {
            max = *v;
        }
    }
    max
}

/// shrunk to a point or a segment, with no margin.
fn discrete_geom(o: &Obj) -> bool {
    if o.margin != 0.0 {
        return false;
    }
    if matches!(o.kind, Kind::Point | Kind::Line) {
        return true;
    }
    o.kind != Kind::Flex && matches!(o.ty, GeomType::Mesh | GeomType::Box | GeomType::HField)
}

fn support(o1: &mut Obj, o2: &mut Obj, dir: V3, dir_neg: V3) -> Vertex {
    let mut v1 = o1.support(dir);
    if o1.margin > 0.0 && o1.shape {
        let m = o1.margin / 2.0;
        for k in 0..3 {
            v1[k] += dir[k] * m;
        }
    }
    let mut v2 = o2.support(dir_neg);
    if o2.margin > 0.0 && o2.shape {
        let m = o2.margin / 2.0;
        for k in 0..3 {
            v2[k] += dir_neg[k] * m;
        }
    }
    Vertex {
        vert: sub(v1, v2),
        vert1: v1,
        vert2: v2,
        index1: o1.vertindex,
        index2: o2.vertindex,
    }
}

fn gjk_support(o1: &mut Obj, o2: &mut Obj, x_k: V3, x_norm: f64) -> Vertex {
    let dir_neg = scl(x_k, 1.0 / x_norm);
    let dir = scl(dir_neg, -1.0);
    support(o1, o2, dir, dir_neg)
}

fn lincomb(coef: &[f64], n: usize, v: [V3; 4]) -> V3 {
    let mut r = [0.0; 3];
    for k in 0..3 {
        r[k] = match n {
            0 => 0.0,
            1 => coef[0] * v[0][k],
            2 => coef[0] * v[0][k] + coef[1] * v[1][k],
            3 => coef[0] * v[0][k] + coef[1] * v[1][k] + coef[2] * v[2][k],
            _ => coef[0] * v[0][k] + coef[1] * v[1][k] + coef[2] * v[2][k] + coef[3] * v[3][k],
        };
    }
    r
}

fn gjk(st: &mut Status, o1: &mut Obj, o2: &mut Obj) {
    // Distances are wanted even without contact.
    let get_dist = st.dist_cutoff > 0.0;
    let mut simplex = [[0.0; 3]; 4];
    let mut simplex1 = [[0.0; 3]; 4];
    let mut simplex2 = [[0.0; 3]; 4];
    let mut index1 = [0i32; 4];
    let mut index2 = [0i32; 4];
    let mut n = 0usize;
    let mut k = 0usize;
    let kmax = st.max_iterations;
    let mut lambda = [0.0; 4];
    let tol2 = st.tolerance * st.tolerance;
    st.separated = false;
    o1.nsupp = 0;
    o2.nsupp = 0;

    // Two discrete geoms converge in finitely many steps: no tolerance.
    let discrete = discrete_geom(o1) && discrete_geom(o2);
    let epsilon = if discrete { 0.0 } else { tol2 / 2.0 };
    // Distances below the tolerance are resolved for discrete shapes and
    // distance queries.
    let min_norm = if discrete || get_dist {
        MINVAL
    } else {
        st.tolerance
    };

    let mut x_k = sub(st.x1[0], st.x2[0]);
    let mut x_norm = norm(x_k);
    if x_norm < MINVAL {
        x_k = [1.0, 0.0, 0.0];
        x_norm = 1.0;
    }

    while k < kmax {
        let v = gjk_support(o1, o2, x_k, x_norm);
        simplex[n] = v.vert;
        simplex1[n] = v.vert1;
        simplex2[n] = v.vert2;
        index1[n] = v.index1;
        index2[n] = v.index2;
        let s_k = v.vert;

        // `lower / x_norm` bounds the geoms' distance from below.
        let lower = dot(x_k, s_k);
        if !get_dist {
            if lower > 0.0 {
                st.separated = true;
                st.gjk_iterations = k;
                st.nx = 0;
                st.dist[0] = MAX_LIMIT;
                return;
            }
        } else if lower > 0.0 {
            st.separated = true;
            if st.dist_cutoff < MAX_LIMIT && lower >= st.dist_cutoff * x_norm {
                st.gjk_iterations = k;
                st.nx = 0;
                st.dist[0] = MAX_LIMIT;
                return;
            }
        }

        // The first iteration: the simplex is the support point.
        if n == 0 {
            n = 1;
            lambda[0] = 1.0;
            let x_next_norm = norm(s_k);
            x_k = s_k;
            x_norm = x_next_norm;
            if x_next_norm < MINVAL {
                break;
            }
            k += 1;
            continue;
        }

        // The Frank-Wolfe duality gap.
        let diff = [x_k[0] - s_k[0], x_k[1] - s_k[1], x_k[2] - s_k[2]];
        if dot(x_k, diff) < epsilon {
            break;
        }

        // The closest point of the simplex to the origin.
        let m = n + 1;
        let (p_dim, p_out) = subdistance(&mut lambda, m, &simplex);

        // Drop the vertices that no longer carry it.
        n = 0;
        for i in 0..m {
            if lambda[i] == 0.0 {
                continue;
            }
            if n != i {
                simplex[n] = simplex[i];
                simplex1[n] = simplex1[i];
                simplex2[n] = simplex2[i];
                index1[n] = index1[i];
                index2[n] = index2[i];
            }
            lambda[n] = lambda[i];
            n += 1;
        }
        if n < 1 {
            st.gjk_iterations = k;
            st.nx = 0;
            st.dist[0] = MAX_LIMIT;
            st.separated = true;
            return;
        }

        // A tetrahedron around the origin.
        if n == 4 {
            if !st.separated {
                x_norm = 0.0;
            }
            break;
        }

        // The next point: the affine-hull projection the sub-distance
        // algorithm worked out, or one recomputed for a simplex that
        // shrank.
        let x_next = if p_dim == n {
            p_out
        } else {
            let mut proj = None;
            if n == 3 {
                proj = project_origin_plane(simplex[0], simplex[1], simplex[2]);
            } else if n == 2 {
                proj = project_origin_line(simplex[0], simplex[1]);
            }
            match proj {
                Some(p) => p,
                None => lincomb(&lambda, n, simplex),
            }
        };

        // Converged, or within tolerance for contact; a single vertex
        // cannot seed EPA and only stops at the origin.
        let x_next_norm = norm(x_next);
        let tol = if n > 1 { min_norm } else { MINVAL };
        if x_next_norm < tol || (x_next_norm - x_norm).abs() < MINVAL {
            x_k = x_next;
            x_norm = x_next_norm;
            break;
        }
        x_k = x_next;
        x_norm = x_next_norm;
        k += 1;
    }

    // The approximate witness points.
    if n > 0 {
        st.x1[0] = lincomb(&lambda, n, simplex1);
        st.x2[0] = lincomb(&lambda, n, simplex2);
    }

    // An early exit: a last look at whether the geoms are apart.
    if !st.separated && n < 4 && x_norm >= MINVAL {
        let tmp = gjk_support(o1, o2, x_k, x_norm);
        if dot(x_k, tmp.vert) > 0.0 {
            st.separated = true;
        }
    }

    st.nx = 1;
    st.gjk_iterations = k;
    o1.nsupp = n;
    o2.nsupp = n;
    o1.supp = simplex1;
    o2.supp = simplex2;
    o1.suppind = index1;
    o2.suppind = index2;
    st.dist[0] = x_norm;
}

/// The origin's projection on the plane through three points, or `None`
/// for a degenerate triangle.
fn project_origin_plane(v1: V3, v2: V3, v3: V3) -> Option<V3> {
    let diff21 = sub(v2, v1);
    let diff31 = sub(v3, v1);
    let diff32 = sub(v3, v2);

    // The vertex nearest the origin, which cancels least in `n·v`.
    let (d1, d2, d3) = (dot(v1, v1), dot(v2, v2), dot(v3, v3));
    let vmin = if d1 <= d2 && d1 <= d3 {
        v1
    } else if d2 <= d3 {
        v2
    } else {
        v3
    };

    let n = cross(diff32, diff21);
    let nv = dot(n, vmin);
    let nn = dot(n, n);
    if nn == 0.0 {
        return None;
    }
    if nv != 0.0 && nn > MINVAL {
        return Some(scl(n, nv / nn));
    }
    let n = cross(diff21, diff31);
    let nv = dot(n, vmin);
    let nn = dot(n, n);
    if nn == 0.0 {
        return None;
    }
    if nv != 0.0 && nn > MINVAL {
        return Some(scl(n, nv / nn));
    }
    let n = cross(diff31, diff32);
    let nv = dot(n, vmin);
    let nn = dot(n, n);
    if nn == 0.0 {
        return None;
    }
    Some(scl(n, nv / nn))
}

/// The origin's projection on the line through two points, or `None` when
/// they coincide.
fn project_origin_line(v1: V3, v2: V3) -> Option<V3> {
    let diff = sub(v2, v1);
    let dd = dot(diff, diff);
    if dd < MINVAL2 {
        return None;
    }
    let vmin = if dot(v1, v1) <= dot(v2, v2) { v1 } else { v2 };
    let temp = scl(cross(vmin, diff), 1.0 / dd);
    Some(cross(diff, temp))
}

fn same_sign2(a: f64, b: f64) -> i32 {
    if a > 0.0 && b > 0.0 {
        return 1;
    }
    if a < 0.0 && b < 0.0 {
        return -1;
    }
    0
}

/// The sub-distance algorithm (Montanari et al.): the barycentric
/// coordinates of the simplex's point nearest the origin, and the
/// affine-hull projection with its vertex count (2 or 3) when it has one.
fn subdistance(lambda: &mut [f64; 4], n: usize, simplex: &[V3; 4]) -> (usize, V3) {
    *lambda = [0.0; 4];
    let (s1, s2, s3, s4) = (simplex[0], simplex[1], simplex[2], simplex[3]);
    match n {
        4 => {
            let (l, dim, p) = s3d(s1, s2, s3, s4);
            *lambda = l;
            (dim, p)
        }
        3 => {
            let (l, dim, p) = s2d(s1, s2, s3);
            lambda[..3].copy_from_slice(&l);
            (dim, p)
        }
        2 => {
            let (l, dim, p) = s1d(s1, s2);
            lambda[..2].copy_from_slice(&l);
            (dim, p)
        }
        _ => {
            lambda[0] = 1.0;
            (0, [0.0; 3])
        }
    }
}

fn s3d(s1: V3, s2: V3, s3: V3, s4: V3) -> ([f64; 4], usize, V3) {
    let c41 = -det3(s2, s3, s4);
    let c42 = det3(s1, s3, s4);
    let c43 = -det3(s1, s2, s4);
    let c44 = det3(s1, s2, s3);
    let m_det = c41 + c42 + c43 + c44;
    let comp1 = same_sign2(m_det, c41);
    let comp2 = same_sign2(m_det, c42);
    let comp3 = same_sign2(m_det, c43);
    let comp4 = same_sign2(m_det, c44);
    if comp1 != 0 && comp2 != 0 && comp3 != 0 && comp4 != 0 {
        return (
            [c41 / m_det, c42 / m_det, c43 / m_det, c44 / m_det],
            0,
            [0.0; 3],
        );
    }
    let mut lambda = [0.0; 4];
    let mut dmin = MAX_LIMIT;
    let mut best_dim = 0;
    let mut best_p = [0.0; 3];
    let face = |a: V3, b: V3, c: V3| {
        let (l, dim, p) = s2d(a, b, c);
        let x = lincomb(&l, 3, [a, b, c, [0.0; 3]]);
        (l, dot(x, x), dim, p)
    };
    if comp1 == 0 {
        let (l, d, dim, p) = face(s2, s3, s4);
        lambda = [0.0, l[0], l[1], l[2]];
        dmin = d;
        best_dim = dim;
        if dim != 0 {
            best_p = p;
        }
    }
    if comp2 == 0 {
        let (l, d, dim, p) = face(s1, s3, s4);
        if d < dmin {
            lambda = [l[0], 0.0, l[1], l[2]];
            dmin = d;
            best_dim = dim;
            if dim != 0 {
                best_p = p;
            }
        }
    }
    if comp3 == 0 {
        let (l, d, dim, p) = face(s1, s2, s4);
        if d < dmin {
            lambda = [l[0], l[1], 0.0, l[2]];
            dmin = d;
            best_dim = dim;
            if dim != 0 {
                best_p = p;
            }
        }
    }
    if comp4 == 0 {
        let (l, d, dim, p) = face(s1, s2, s3);
        if d < dmin {
            lambda = [l[0], l[1], l[2], 0.0];
            best_dim = dim;
            if dim != 0 {
                best_p = p;
            }
        }
    }
    (lambda, best_dim, best_p)
}

fn s2d(s1: V3, s2: V3, s3: V3) -> ([f64; 3], usize, V3) {
    let (mut comp1, mut comp2, mut comp3) = (0, 0, 0);
    if let Some(p_o) = project_origin_plane(s1, s2, s3) {
        // The minors of the simplex's matrix; the axis of the largest is
        // left out.
        let d21 = [s2[0] - s1[0], s2[1] - s1[1], s2[2] - s1[2]];
        let d31 = [s3[0] - s1[0], s3[1] - s1[1], s3[2] - s1[2]];
        let m14 = d21[1] * d31[2] - d21[2] * d31[1];
        let m24 = d21[0] * d31[2] - d21[2] * d31[0];
        let m34 = d21[0] * d31[1] - d21[1] * d31[0];
        let (mu1, mu2, mu3) = (m14.abs(), m24.abs(), m34.abs());
        let (m_max, x, y) = if mu1 >= mu2 && mu1 >= mu3 {
            (m14, 1, 2)
        } else if mu2 >= mu3 {
            (m24, 0, 2)
        } else {
            (m34, 0, 1)
        };
        let d1 = [s1[x] - p_o[x], s1[y] - p_o[y]];
        let d2 = [s2[x] - p_o[x], s2[y] - p_o[y]];
        let d3 = [s3[x] - p_o[x], s3[y] - p_o[y]];
        // The signed areas of the projection with each pair of vertices.
        let c31 = d2[0] * d3[1] - d3[0] * d2[1];
        let c32 = d3[0] * d1[1] - d1[0] * d3[1];
        let c33 = d1[0] * d2[1] - d2[0] * d1[1];
        comp1 = same_sign2(m_max, c31);
        comp2 = same_sign2(m_max, c32);
        comp3 = same_sign2(m_max, c33);
        if comp1 != 0 && comp2 != 0 && comp3 != 0 {
            let m_det = c31 + c32 + c33;
            return ([c31 / m_det, c32 / m_det, c33 / m_det], 3, p_o);
        }
    }
    let mut lambda = [0.0; 3];
    let mut dmin = MAX_LIMIT;
    let mut best_dim = 0;
    let mut best_p = [0.0; 3];
    let edge = |a: V3, b: V3| {
        let (l, dim, p) = s1d(a, b);
        let x = lincomb(&l, 2, [a, b, [0.0; 3], [0.0; 3]]);
        (l, dot(x, x), dim, p)
    };
    if comp1 == 0 {
        let (l, d, dim, p) = edge(s2, s3);
        lambda = [0.0, l[0], l[1]];
        dmin = d;
        best_dim = dim;
        if dim != 0 {
            best_p = p;
        }
    }
    if comp2 == 0 {
        let (l, d, dim, p) = edge(s1, s3);
        if d < dmin {
            lambda = [l[0], 0.0, l[1]];
            dmin = d;
            best_dim = dim;
            if dim != 0 {
                best_p = p;
            }
        }
    }
    if comp3 == 0 {
        let (l, d, dim, p) = edge(s1, s2);
        if d < dmin {
            lambda = [l[0], l[1], 0.0];
            best_dim = dim;
            if dim != 0 {
                best_p = p;
            }
        }
    }
    (lambda, best_dim, best_p)
}

fn s1d(s1: V3, s2: V3) -> ([f64; 2], usize, V3) {
    let Some(p_o) = project_origin_line(s1, s2) else {
        return ([0.0, 1.0], 0, [0.0; 3]);
    };
    // The axis on which the segment casts its longest shadow.
    let mut mu_max = s1[0] - s2[0];
    let mut index = 0;
    let mu = s1[1] - s2[1];
    if mu.abs() >= mu_max.abs() {
        mu_max = mu;
        index = 1;
    }
    let mu = s1[2] - s2[2];
    if mu.abs() >= mu_max.abs() {
        mu_max = mu;
        index = 2;
    }
    let c1 = p_o[index] - s2[index];
    let c2 = s1[index] - p_o[index];
    let comp1 = same_sign2(mu_max, c1);
    let comp2 = same_sign2(mu_max, c2);
    if comp1 != 0 && comp2 != 0 {
        ([c1 / mu_max, c2 / mu_max], 2, p_o)
    } else if comp1 != 0 {
        ([1.0, 0.0], 0, [0.0; 3])
    } else {
        ([0.0, 1.0], 0, [0.0; 3])
    }
}

// ---- EPA

#[derive(Debug, Clone, Copy)]
struct Face {
    verts: [usize; 3],
    /// The faces across the edges (v1,v2), (v2,v3), (v3,v1).
    adj: [usize; 3],
    /// The origin's projection on the face, pointing out of the polytope.
    v: V3,
    /// Its squared norm, negative when the origin is outside the face.
    dist2: f64,
    /// Its place in the map; -1 not in it, -2 deleted.
    index: i32,
}

struct Polytope {
    verts: Vec<Vertex>,
    faces: Vec<Face>,
    maxfaces: usize,
    center: V3,
    /// The faces still candidates for the closest one.
    map: Vec<usize>,
    hz_indices: Vec<usize>,
    hz_edges: Vec<usize>,
    /// Counts the edges that did not fit too.
    hz_nedges: usize,
    hz_max: usize,
    hz_w: V3,
}

/// `copySimplex`.
fn copy_simplex(pt: &Polytope, o1: &mut Obj, o2: &mut Obj, v: &[usize]) {
    o1.nsupp = v.len();
    o2.nsupp = v.len();
    for (i, &vi) in v.iter().enumerate() {
        o1.supp[i] = pt.verts[vi].vert1;
        o2.supp[i] = pt.verts[vi].vert2;
        o1.suppind[i] = pt.verts[vi].index1;
        o2.suppind[i] = pt.verts[vi].index2;
    }
}

fn reset_polytope(pt: &mut Polytope) {
    pt.faces.clear();
    pt.verts.clear();
    pt.map.clear();
}

fn init_face_map(pt: &mut Polytope, n: usize) {
    pt.map.clear();
    for i in 0..n {
        pt.map.push(i);
        pt.faces[i].index = i as i32;
    }
}

/// `replaceSimplex2` and `replaceSimplex3`.
fn replace_simplex(pt: &mut Polytope, o1: &mut Obj, o2: &mut Obj, v: &[usize]) {
    copy_simplex(pt, o1, o2, v);
    reset_polytope(pt);
}

/// Whether the origin lies strictly between `v1` and `v2`.
fn origin_on_edge(v1: V3, v2: V3) -> bool {
    if dot(v1, v2) < 0.0 {
        if let Some(p) = project_origin_line(v1, v2) {
            return dot(p, p) < MINEPATOL2;
        }
    }
    false
}

/// `replaceBestSimplex3`: the better of (v1, va, vb) and (v2, vb, va).
fn replace_best_simplex3(
    pt: &mut Polytope,
    o1: &mut Obj,
    o2: &mut Obj,
    v1i: usize,
    v2i: usize,
    vai: usize,
    vbi: usize,
) {
    let v1 = pt.verts[v1i].vert;
    let v2 = pt.verts[v2i].vert;
    let va = pt.verts[vai].vert;
    let vb = pt.verts[vbi].vert;
    let n1 = cross(sub(va, v1), sub(vb, v1));
    let nn1 = dot(n1, n1);
    let n2 = cross(sub(vb, v2), sub(va, v2));
    let nn2 = dot(n2, n2);
    if nn1 < MINVAL && nn2 >= MINVAL {
        replace_simplex(pt, o1, o2, &[v2i, vbi, vai]);
        return;
    }
    if nn2 < MINVAL && nn1 >= MINVAL {
        replace_simplex(pt, o1, o2, &[v1i, vai, vbi]);
        return;
    }
    let z = [0.0; 3];
    let (l1, _, _) = s2d(v1, va, vb);
    let p1 = lincomb(&l1, 3, [v1, va, vb, z]);
    let d1 = dot(p1, p1);
    let (l2, _, _) = s2d(v2, vb, va);
    let p2 = lincomb(&l2, 3, [v2, vb, va, z]);
    let d2 = dot(p2, p2);
    if d2 < d1 {
        replace_simplex(pt, o1, o2, &[v2i, vbi, vai]);
    } else {
        replace_simplex(pt, o1, o2, &[v1i, vai, vbi]);
    }
}

fn same_side(p0: V3, p1: V3, p2: V3, p3: V3) -> bool {
    let n = cross(sub(p1, p0), sub(p2, p0));
    let dot1 = dot(n, sub(p3, p0));
    let dot2 = dot(n, scl(p0, -1.0));
    (dot1 > 0.0 && dot2 > 0.0) || (dot1 < 0.0 && dot2 < 0.0)
}

fn test_tetra(p0: V3, p1: V3, p2: V3, p3: V3) -> bool {
    same_side(p0, p1, p2, p3)
        && same_side(p1, p2, p3, p0)
        && same_side(p2, p3, p0, p1)
        && same_side(p3, p0, p1, p2)
}

/// The rotation by 120 degrees about `axis`.
fn rotmat(axis: V3) -> M3 {
    let n = norm(axis);
    let (u1, u2, u3) = (axis[0] / n, axis[1] / n, axis[2] / n);
    let sin = 0.86602540378;
    let cos = -0.5;
    [
        cos + u1 * u1 * (1.0 - cos),
        u1 * u2 * (1.0 - cos) - u3 * sin,
        u1 * u3 * (1.0 - cos) + u2 * sin,
        u2 * u1 * (1.0 - cos) + u3 * sin,
        cos + u2 * u2 * (1.0 - cos),
        u2 * u3 * (1.0 - cos) - u1 * sin,
        u1 * u3 * (1.0 - cos) - u2 * sin,
        u2 * u3 * (1.0 - cos) + u1 * sin,
        cos + u3 * u3 * (1.0 - cos),
    ]
}

/// Whether the ray v1→v2 passes through the triangle (v3, v4, v5) within
/// `tol` (nonzero), and the three signed volumes.
fn ray_triangle(v1: V3, v2: V3, v3: V3, v4: V3, v5: V3, tol: f64) -> (i32, V3) {
    let diff12 = sub(v2, v1);
    let diff13 = sub(v3, v1);
    let diff14 = sub(v4, v1);
    let diff15 = sub(v5, v1);
    let det = [
        det3(diff13, diff14, diff12),
        det3(diff14, diff15, diff12),
        det3(diff15, diff13, diff12),
    ];
    if det[0] >= tol && det[1] >= tol && det[2] >= tol {
        return (1, det);
    }
    if det[0] <= -tol && det[1] <= -tol && det[2] <= -tol {
        return (-1, det);
    }
    (0, det)
}

fn epa_support(pt: &mut Polytope, o1: &mut Obj, o2: &mut Obj, d: V3, dnorm: f64) -> usize {
    let mut dir = [1.0, 0.0, 0.0];
    let mut dir_neg = [-1.0, 0.0, 0.0];
    if dnorm > MINVAL {
        dir = [d[0] / dnorm, d[1] / dnorm, d[2] / dnorm];
        dir_neg = scl(dir, -1.0);
    }
    pt.verts.push(support(o1, o2, dir, dir_neg));
    pt.verts.len() - 1
}

fn insert_vertex(pt: &mut Polytope, o1: &Obj, o2: &Obj, i: usize) -> usize {
    pt.verts.push(Vertex {
        vert: sub(o1.supp[i], o2.supp[i]),
        vert1: o1.supp[i],
        vert2: o2.supp[i],
        index1: o1.suppind[i],
        index2: o2.suppind[i],
    });
    pt.verts.len() - 1
}

/// Adds a face; returns its squared distance to the origin (zero when
/// the face is degenerate).
fn attach_face(pt: &mut Polytope, v1: usize, v2: usize, v3: usize, adj: [usize; 3]) -> f64 {
    pt.faces.push(Face {
        verts: [v1, v2, v3],
        adj,
        v: [0.0; 3],
        dist2: 0.0,
        index: 0,
    });
    let fi = pt.faces.len() - 1;
    let Some(v) = project_origin_plane(pt.verts[v3].vert, pt.verts[v2].vert, pt.verts[v1].vert)
    else {
        return 0.0;
    };
    let dist2 = dot(v, v);
    let outward = sub(pt.verts[v1].vert, pt.center);
    let face = &mut pt.faces[fi];
    if dot(v, outward) < 0.0 {
        face.v = scl(v, -1.0);
        face.dist2 = -dist2;
    } else {
        face.v = v;
        face.dist2 = dist2;
    }
    face.index = -1;
    dist2
}

/// A polytope from a segment through the origin.
fn polytope2(pt: &mut Polytope, st: &Status, o1: &mut Obj, o2: &mut Obj) -> EpaStatus {
    let v1i = insert_vertex(pt, o1, o2, 0);
    let v2i = insert_vertex(pt, o1, o2, 1);
    let v1 = pt.verts[v1i].vert;
    let v2 = pt.verts[v2i].vert;
    let diff = sub(v2, v1);

    // The axis the segment is least along.
    let mut value = MAX_LIMIT;
    let mut index = 0;
    for i in 0..3 {
        if diff[i].abs() < value {
            value = diff[i].abs();
            index = i;
        }
    }
    let mut e = [0.0; 3];
    e[index] = 1.0;
    let d1 = cross(e, diff);
    // Three directions 120 degrees apart around the segment.
    let r = rotmat(diff);
    let d2 = mat_vec(&r, d1);
    let d3 = mat_vec(&r, d2);
    let v3i = epa_support(pt, o1, o2, d1, norm(d1));
    let v4i = epa_support(pt, o1, o2, d2, norm(d2));
    let v5i = epa_support(pt, o1, o2, d3, norm(d3));

    // An equator that does not enclose the segment is widened across the
    // edge the segment lies outside of.
    let diff2 = dot(diff, diff);
    let tol = MINVAL * diff2 * diff2.sqrt();
    let (hit, det) = ray_triangle(
        v1,
        v2,
        pt.verts[v3i].vert,
        pt.verts[v4i].vert,
        pt.verts[v5i].vert,
        tol,
    );
    if hit == 0 {
        let (mut vai, mut vbi, mut vci) = (v5i, v3i, v4i);
        if det[0] <= det[1] && det[0] <= det[2] {
            (vai, vbi, vci) = (v3i, v4i, v5i);
        } else if det[1] <= det[0] && det[1] <= det[2] {
            (vai, vbi, vci) = (v4i, v5i, v3i);
        }
        let va = pt.verts[vai].vert;
        let vb = pt.verts[vbi].vert;
        let vc = pt.verts[vci].vert;
        let edge = sub(vb, va);
        let d1c = sub(vc, v1);
        let mut d4 = cross(edge, diff);
        // A small tilt along the segment breaks axis-aligned ties.
        let sign = if dot(d1c, diff) >= diff2 / 2.0 {
            1e-3
        } else {
            -1e-3
        };
        d4 = add_scl(d4, diff, sign * norm(edge));
        let v6i = epa_support(pt, o1, o2, d4, norm(d4));
        let v6 = pt.verts.pop().unwrap();
        debug_assert_eq!(v6i, pt.verts.len());
        if ray_triangle(v1, v2, v6.vert, vb, vc, tol).0 != 0 {
            pt.verts[vai] = v6;
        } else if ray_triangle(v1, v2, va, v6.vert, vc, tol).0 != 0 {
            pt.verts[vbi] = v6;
        } else if ray_triangle(v1, v2, va, vb, v6.vert, tol).0 != 0 {
            pt.verts[vci] = v6;
        }
    }
    let v3 = pt.verts[v3i].vert;
    let v4 = pt.verts[v4i].vert;
    let v5 = pt.verts[v5i].vert;
    for i in 0..3 {
        pt.center[i] = 0.2 * (v1[i] + v2[i] + v3[i] + v4[i] + v5[i]);
    }

    // The hexahedron; a face through the origin restarts from a triangle.
    if attach_face(pt, v1i, v3i, v4i, [1, 3, 2]) < MINDIST2 {
        replace_best_simplex3(pt, o1, o2, v1i, v2i, v3i, v4i);
        return polytope3(pt, st, o1, o2, false);
    }
    if attach_face(pt, v1i, v5i, v3i, [2, 4, 0]) < MINDIST2 {
        replace_best_simplex3(pt, o1, o2, v1i, v2i, v5i, v3i);
        return polytope3(pt, st, o1, o2, false);
    }
    if attach_face(pt, v1i, v4i, v5i, [0, 5, 1]) < MINDIST2 {
        replace_best_simplex3(pt, o1, o2, v1i, v2i, v4i, v5i);
        return polytope3(pt, st, o1, o2, false);
    }
    if attach_face(pt, v2i, v4i, v3i, [5, 0, 4]) < MINDIST2 {
        replace_best_simplex3(pt, o1, o2, v1i, v2i, v3i, v4i);
        return polytope3(pt, st, o1, o2, false);
    }
    if attach_face(pt, v2i, v3i, v5i, [3, 1, 5]) < MINDIST2 {
        replace_best_simplex3(pt, o1, o2, v1i, v2i, v5i, v3i);
        return polytope3(pt, st, o1, o2, false);
    }
    if attach_face(pt, v2i, v5i, v4i, [4, 2, 3]) < MINDIST2 {
        replace_best_simplex3(pt, o1, o2, v1i, v2i, v4i, v5i);
        return polytope3(pt, st, o1, o2, false);
    }

    // The hexahedron must be convex.
    if ray_triangle(v1, v2, v3, v4, v5, 0.0).0 == 0 {
        for i in 0..6 {
            if pt.faces[i].dist2.abs() < MINEPATOL2 {
                let vai = [v3i, v5i, v4i][i % 3];
                let vbi = [v4i, v3i, v5i][i % 3];
                replace_best_simplex3(pt, o1, o2, v1i, v2i, vai, vbi);
                return polytope3(pt, st, o1, o2, false);
            }
        }
        return EpaStatus::P2NonConvex;
    }
    init_face_map(pt, 6);
    EpaStatus::Success
}

/// The affine coordinates of `p` on the triangle.
fn tri_affine_coord(v1: V3, v2: V3, v3: V3, p: V3) -> V3 {
    let d21 = [v2[0] - v1[0], v2[1] - v1[1], v2[2] - v1[2]];
    let d31 = [v3[0] - v1[0], v3[1] - v1[1], v3[2] - v1[2]];
    let m14 = d21[1] * d31[2] - d21[2] * d31[1];
    let m24 = d21[0] * d31[2] - d21[2] * d31[0];
    let m34 = d21[0] * d31[1] - d21[1] * d31[0];
    let (mu1, mu2, mu3) = (m14.abs(), m24.abs(), m34.abs());
    let (x, y) = if mu1 >= mu2 && mu1 >= mu3 {
        (1, 2)
    } else if mu2 >= mu3 {
        (0, 2)
    } else {
        (0, 1)
    };
    let d1 = [v1[x] - p[x], v1[y] - p[y]];
    let d2 = [v2[x] - p[x], v2[y] - p[y]];
    let d3 = [v3[x] - p[x], v3[y] - p[y]];
    let c31 = d2[0] * d3[1] - d3[0] * d2[1];
    let c32 = d3[0] * d1[1] - d1[0] * d3[1];
    let c33 = d1[0] * d2[1] - d2[0] * d1[1];
    let m_det = c31 + c32 + c33;
    [c31 / m_det, c32 / m_det, c33 / m_det]
}

fn tri_point_intersect(v1: V3, v2: V3, v3: V3, p: V3) -> bool {
    let l = tri_affine_coord(v1, v2, v3, p);
    // Written as MuJoCo does, so a NaN coordinate is not a miss.
    if l[0] < 0.0 || l[1] < 0.0 || l[2] < 0.0 {
        return false;
    }
    let pr = [
        v1[0] * l[0] + v2[0] * l[1] + v3[0] * l[2],
        v1[1] * l[0] + v2[1] * l[1] + v3[1] * l[2],
        v1[2] * l[0] + v2[2] * l[1] + v3[2] * l[2],
    ];
    norm(sub(pr, p)) < MINVAL
}

/// `recoverHexa`: when the pole axis misses the equator triangle, swap
/// poles and equator (true) or fall back to a tetrahedron (false).
fn recover_hexa(idx: &mut [usize; 5], det: V3) -> bool {
    let [i1, i2, i3, i4, i5] = *idx;
    if det[0] > 0.0 && det[1] < -MINVAL && det[2] < -MINVAL {
        *idx = [i3, i5, i4, i1, i2];
        return true;
    }
    if det[1] > 0.0 && det[2] < -MINVAL && det[0] < -MINVAL {
        *idx = [i1, i5, i4, i2, i3];
        return true;
    }
    if det[2] > 0.0 && det[0] < -MINVAL && det[1] < -MINVAL {
        *idx = [i2, i5, i4, i3, i1];
        return true;
    }
    if det[0] <= det[1] && det[0] <= det[2] {
        idx[0] = i1;
        idx[1] = i2;
    } else if det[1] <= det[0] && det[1] <= det[2] {
        idx[0] = i2;
        idx[1] = i3;
    } else {
        idx[0] = i3;
        idx[1] = i1;
    }
    false
}

/// A polytope from a triangle through the origin.
fn polytope3(
    pt: &mut Polytope,
    st: &Status,
    o1: &mut Obj,
    o2: &mut Obj,
    allow_p2: bool,
) -> EpaStatus {
    let v1i = insert_vertex(pt, o1, o2, 0);
    let v2i = insert_vertex(pt, o1, o2, 1);
    let v3i = insert_vertex(pt, o1, o2, 2);
    let mut v1 = pt.verts[v1i].vert;
    let mut v2 = pt.verts[v2i].vert;
    let mut v3 = pt.verts[v3i].vert;

    let n = cross(sub(v2, v1), sub(v3, v1));
    let n_norm = norm(n);
    if n_norm < MINVAL {
        return EpaStatus::P3BadNormal;
    }
    let n_neg = scl(n, -1.0);
    let v5i = epa_support(pt, o1, o2, n_neg, n_norm);
    let v4i = epa_support(pt, o1, o2, n, n_norm);
    let mut v4 = pt.verts[v4i].vert;
    let mut v5 = pt.verts[v5i].vert;

    if tri_point_intersect(v1, v2, v3, v4) {
        return EpaStatus::P3InvalidV4;
    }
    if tri_point_intersect(v1, v2, v3, v5) {
        return EpaStatus::P3InvalidV5;
    }
    // The poles must be off the triangle's plane.
    let d4 = sub(v4, v1);
    let d5 = sub(v5, v1);
    if dot(n, d4) < MINEPATOL * n_norm || dot(n_neg, d5) < MINEPATOL * n_norm {
        return EpaStatus::P3OriginOnFace;
    }

    // A hexahedron that is not convex is recovered from the hull.
    let mut idx = [v1i, v2i, v3i, v4i, v5i];
    let mut is_hexa = true;
    let (hit, det) = ray_triangle(v4, v5, v1, v2, v3, 0.0);
    if hit == 0 {
        is_hexa = recover_hexa(&mut idx, det);
        v1 = pt.verts[idx[0]].vert;
        v2 = pt.verts[idx[1]].vert;
        v3 = pt.verts[idx[2]].vert;
        v4 = pt.verts[idx[3]].vert;
        v5 = pt.verts[idx[4]].vert;
    }

    let (dist0, dist1, dist2, dist3);
    let (mut dist4, mut dist5) = (MAX_LIMIT, MAX_LIMIT);
    if is_hexa {
        for i in 0..3 {
            pt.center[i] = 0.2 * (v1[i] + v2[i] + v3[i] + v4[i] + v5[i]);
        }
        dist0 = attach_face(pt, idx[3], idx[0], idx[1], [1, 3, 2]);
        dist1 = attach_face(pt, idx[3], idx[2], idx[0], [2, 4, 0]);
        dist2 = attach_face(pt, idx[3], idx[1], idx[2], [0, 5, 1]);
        dist3 = attach_face(pt, idx[4], idx[1], idx[0], [5, 0, 4]);
        dist4 = attach_face(pt, idx[4], idx[0], idx[2], [3, 1, 5]);
        dist5 = attach_face(pt, idx[4], idx[2], idx[1], [4, 2, 3]);
    } else {
        pt.center = scl(add(add(add(v1, v2), v4), v5), 0.25);
        dist0 = attach_face(pt, idx[0], idx[1], idx[3], [1, 3, 2]);
        dist1 = attach_face(pt, idx[0], idx[4], idx[1], [2, 3, 0]);
        dist2 = attach_face(pt, idx[0], idx[3], idx[4], [0, 3, 1]);
        dist3 = attach_face(pt, idx[4], idx[3], idx[1], [2, 0, 1]);
    }

    if dist0 < MINDIST3
        || dist1 < MINDIST3
        || dist2 < MINDIST3
        || dist3 < MINDIST3
        || dist4 < MINDIST3
        || dist5 < MINDIST3
    {
        if allow_p2 {
            let (a, b, c) = (pt.verts[v1i].vert, pt.verts[v2i].vert, pt.verts[v3i].vert);
            if origin_on_edge(a, b) {
                replace_simplex(pt, o1, o2, &[v1i, v2i]);
                return polytope2(pt, st, o1, o2);
            }
            if origin_on_edge(b, c) {
                replace_simplex(pt, o1, o2, &[v2i, v3i]);
                return polytope2(pt, st, o1, o2);
            }
            if origin_on_edge(c, a) {
                replace_simplex(pt, o1, o2, &[v3i, v1i]);
                return polytope2(pt, st, o1, o2);
            }
        }
        return EpaStatus::P3OriginOnFace;
    }

    // The polytope must contain the origin.
    let tol2 = st.tolerance * st.tolerance;
    if is_hexa {
        if (!same_side(v4, v1, v2, v3) && dist0 >= tol2)
            || (!same_side(v4, v3, v1, v2) && dist1 >= tol2)
            || (!same_side(v4, v2, v3, v1) && dist2 >= tol2)
            || (!same_side(v5, v2, v1, v3) && dist3 >= tol2)
            || (!same_side(v5, v1, v3, v2) && dist4 >= tol2)
            || (!same_side(v5, v3, v2, v1) && dist5 >= tol2)
        {
            return EpaStatus::P3MissingOrigin;
        }
    } else if (!same_side(v1, v2, v4, v5) && dist0 >= tol2)
        || (!same_side(v1, v5, v2, v4) && dist1 >= tol2)
        || (!same_side(v1, v4, v5, v2) && dist2 >= tol2)
        || (!same_side(v5, v4, v2, v1) && dist3 >= tol2)
    {
        return EpaStatus::P3MissingOrigin;
    }
    let nf = pt.faces.len();
    init_face_map(pt, nf);
    EpaStatus::Success
}

/// A polytope from a tetrahedron around the origin.
fn polytope4(pt: &mut Polytope, st: &Status, o1: &mut Obj, o2: &mut Obj) -> EpaStatus {
    let v1 = insert_vertex(pt, o1, o2, 0);
    let v2 = insert_vertex(pt, o1, o2, 1);
    let v3 = insert_vertex(pt, o1, o2, 2);
    let v4 = insert_vertex(pt, o1, o2, 3);
    let (p1, p2, p3, p4) = (
        pt.verts[v1].vert,
        pt.verts[v2].vert,
        pt.verts[v3].vert,
        pt.verts[v4].vert,
    );
    pt.center = scl(add(add(add(p1, p2), p3), p4), 0.25);

    // The origin on a face: restart from that triangle.
    let dist0 = attach_face(pt, v1, v2, v3, [1, 3, 2]);
    if dist0 < MINDIST4 {
        replace_simplex(pt, o1, o2, &[v1, v2, v3]);
        return polytope3(pt, st, o1, o2, true);
    }
    let dist1 = attach_face(pt, v1, v4, v2, [2, 3, 0]);
    if dist1 < MINDIST4 {
        replace_simplex(pt, o1, o2, &[v1, v4, v2]);
        return polytope3(pt, st, o1, o2, true);
    }
    let dist2 = attach_face(pt, v1, v3, v4, [0, 3, 1]);
    if dist2 < MINDIST4 {
        replace_simplex(pt, o1, o2, &[v1, v3, v4]);
        return polytope3(pt, st, o1, o2, true);
    }
    let dist3 = attach_face(pt, v4, v3, v2, [2, 0, 1]);
    if dist3 < MINDIST4 {
        replace_simplex(pt, o1, o2, &[v4, v3, v2]);
        return polytope3(pt, st, o1, o2, true);
    }

    if !test_tetra(p1, p2, p3, p4) {
        let mut dmin = dist0;
        let mut t = [v1, v2, v3];
        if dist1 < dmin {
            dmin = dist1;
            t = [v1, v4, v2];
        }
        if dist2 < dmin {
            dmin = dist2;
            t = [v1, v3, v4];
        }
        if dist3 < dmin {
            dmin = dist3;
            t = [v4, v3, v2];
        }
        if dmin < MINEPATOL2 {
            replace_simplex(pt, o1, o2, &t);
            return polytope3(pt, st, o1, o2, true);
        }
        return EpaStatus::P4MissingOrigin;
    }
    init_face_map(pt, 4);
    EpaStatus::Success
}

fn delete_face(pt: &mut Polytope, fi: usize) {
    let index = pt.faces[fi].index;
    if index >= 0 {
        let last = pt.map.pop().unwrap();
        if (index as usize) < pt.map.len() {
            pt.map[index as usize] = last;
            pt.faces[last].index = index;
        }
    }
    pt.faces[fi].index = -2;
}

/// Adds an edge to the horizon; false when it is full.
fn add_edge(pt: &mut Polytope, index: usize, edge: usize) -> bool {
    let i = pt.hz_nedges;
    pt.hz_nedges += 1;
    if i < pt.hz_max {
        pt.hz_edges.push(edge);
        pt.hz_indices.push(index);
        return true;
    }
    false
}

fn get_edge(face: &Face, vertex: usize) -> usize {
    if face.verts[0] == vertex {
        return 0;
    }
    if face.verts[1] == vertex {
        return 1;
    }
    2
}

/// 1 when the face is visible from the horizon's point (and deleted), 0
/// when not, -1 when the horizon overflowed.
fn horizon_rec(pt: &mut Polytope, fi: usize, e: usize) -> i32 {
    let face = &pt.faces[fi];
    let diff = dot(face.v, pt.hz_w) - face.dist2;
    if diff > MINVAL {
        let abs_dist2 = face.dist2.abs();
        if abs_dist2 > 1.0 {
            let tol = MINEPATOL * abs_dist2.sqrt();
            if diff <= (if tol > MINVAL { tol } else { MINVAL }) {
                return 0;
            }
        }
        return walk_horizon_edges(pt, fi, e + 1, 2, 1);
    }
    0
}

fn walk_horizon_edges(pt: &mut Polytope, fi: usize, start: usize, count: usize, ok: i32) -> i32 {
    let verts = pt.faces[fi].verts;
    delete_face(pt, fi);
    let mut ret = ok;
    for k in 0..count {
        let i = (start + k) % 3;
        let adj = pt.faces[fi].adj[i];
        if pt.faces[adj].index > -2 {
            let adj_edge = get_edge(&pt.faces[adj], verts[(i + 1) % 3]);
            let r = horizon_rec(pt, adj, adj_edge);
            if r < 0 || (r == 0 && !add_edge(pt, adj, adj_edge)) {
                ret = -1;
            }
        }
    }
    ret
}

/// Expands the polytope to the face that best approximates the
/// penetration depth; the witness points go to `st.x1`, `st.x2`.
fn epa(st: &mut Status, pt: &mut Polytope, o1: &mut Obj, o2: &mut Obj) -> Option<usize> {
    let mut upper = MAX_LIMIT;
    let mut upper2 = MAX_LIMIT;
    let mut best_upper = MAX_LIMIT;
    let mut face: Option<usize> = None;
    let mut best_face: Option<usize> = None;
    let discrete = discrete_geom(o1) && discrete_geom(o2);
    let tolerance = if discrete { MINEPATOL } else { st.tolerance };
    let sqrt_max = MAX_LIMIT.sqrt();
    let kmax = st.max_iterations.min(EPA_MAXITER);
    for _k in 0..kmax {
        // The face closest to the origin bounds the depth from below.
        face = None;
        let mut lower2 = MAX_LIMIT;
        for &fi in &pt.map {
            if pt.faces[fi].dist2 < lower2 {
                face = Some(fi);
                lower2 = pt.faces[fi].dist2;
            }
        }
        let Some(fi) = face else {
            face = best_face;
            if face.is_none() {
                st.epa_status = EpaStatus::NoContact;
            }
            break;
        };
        if lower2 > upper2 {
            face = best_face;
            if face.is_none() {
                st.epa_status = EpaStatus::NoContact;
            }
            break;
        }
        if lower2 == 0.0 {
            break;
        }

        // The support point along the face's normal bounds it from above.
        let vnorm = lower2.abs().sqrt();
        let lower = if lower2 >= 0.0 { vnorm } else { -vnorm };
        let fv = pt.faces[fi].v;
        let wi = epa_support(pt, o1, o2, fv, vnorm);
        let w = pt.verts[wi];
        let upper_k = dot(fv, w.vert) / vnorm;
        if upper_k < upper {
            upper = upper_k;
            if upper > 0.0 {
                let upper_max = upper + MINEPATOL * (1.0 + upper);
                upper2 = if upper_max < sqrt_max {
                    upper_max * upper_max
                } else {
                    MAX_LIMIT
                };
            }
        }
        if lower >= 0.0 && (best_face.is_none() || upper_k < best_upper) {
            best_upper = upper_k;
            best_face = face;
        }
        if upper <= 0.0 {
            face = None;
            st.epa_status = EpaStatus::NoContact;
            break;
        }
        if lower >= 0.0 && upper_k - lower < tolerance {
            break;
        }

        // A repeated support point of two discrete geoms: done.
        if discrete {
            let nverts = pt.verts.len() - 1;
            if pt.verts[..nverts]
                .iter()
                .any(|v| w.index1 == v.index1 && w.index2 == v.index2)
            {
                break;
            }
        }

        pt.hz_w = w.vert;
        if walk_horizon_edges(pt, fi, 0, 3, 0) < 0 {
            face = None;
            break;
        }
        if pt.hz_nedges < 3 {
            face = None;
            break;
        }
        let nfaces = pt.faces.len();
        let nedges = pt.hz_nedges;
        if nedges > pt.maxfaces - nfaces {
            break;
        }

        // A little slack below, so rounding does not drop faces.
        let lower_min = lower - MINEPATOL * (1.0 + vnorm);
        let lower2_min = if lower_min > 0.0 {
            lower_min * lower_min
        } else {
            0.0
        };

        for i in 0..nedges {
            let prev = nfaces + if i == 0 { nedges - 1 } else { i - 1 };
            let cur = nfaces + i;
            let next = nfaces + (i + 1) % nedges;
            let hzn_index = pt.hz_indices[i];
            let hzn_edge = pt.hz_edges[i];
            let hv = pt.faces[hzn_index].verts;
            let v1 = hv[hzn_edge];
            let v2 = hv[(hzn_edge + 1) % 3];
            pt.faces[hzn_index].adj[hzn_edge] = cur;
            if attach_face(pt, wi, v2, v1, [prev, hzn_index, next]) == 0.0 {
                pt.map.clear();
                break;
            }
            let nf = pt.faces.len() - 1;
            let d2 = pt.faces[nf].dist2;
            if d2 <= upper2 && (lower2 < 0.0 || d2 >= lower2_min) {
                pt.faces[nf].index = pt.map.len() as i32;
                pt.map.push(nf);
            }
        }
        pt.hz_nedges = 0;
        pt.hz_indices.clear();
        pt.hz_edges.clear();

        if pt.map.is_empty() {
            face = best_face;
            if face.is_none() {
                st.epa_status = EpaStatus::NoContact;
            }
            break;
        }
    }

    if let Some(fi) = face {
        if pt.faces[fi].dist2 < 0.0 {
            face = None;
            st.epa_status = EpaStatus::NoContact;
        }
    }
    if let Some(fi) = face {
        // `epaWitness`.
        let f = pt.faces[fi];
        let (a, b, c) = (
            pt.verts[f.verts[0]],
            pt.verts[f.verts[1]],
            pt.verts[f.verts[2]],
        );
        let lambda = tri_affine_coord(a.vert, b.vert, c.vert, f.v);
        let z = [0.0; 3];
        st.x1[0] = lincomb(&lambda, 3, [a.vert1, b.vert1, c.vert1, z]);
        st.x2[0] = lincomb(&lambda, 3, [a.vert2, b.vert2, c.vert2, z]);
        st.dist[0] = -f.dist2.sqrt();
        if st.dist[0] < 0.0 {
            st.normal = scl(f.v, -1.0 / st.dist[0]);
        }
        st.nx = 1;
        copy_simplex(pt, o1, o2, &f.verts);
    } else {
        st.nx = 0;
        st.dist[0] = 0.0;
    }
    face
}

// ---- multicontact

fn area4(hull: &[V3], a: usize, b: usize, c: usize, d: usize) -> f64 {
    norm(cross(sub(hull[a], hull[c]), sub(hull[b], hull[d]))) / 2.0
}

/// Prunes a convex polygon to a quadrilateral of largest area.
fn hull4(hull: &[V3]) -> [usize; 4] {
    let nhull = hull.len();
    let (mut a, mut b, mut c, mut d) = (0, 1, 2, 3);
    let mut res = [0, 1, 2, 3];
    let mut m = area4(hull, a, b, c, d);
    while a < nhull {
        // a, b, c, d stay distinct and in cyclic order.
        if b == a {
            b = (b + 1) % nhull;
            if c == b {
                c = (c + 1) % nhull;
                if d == c {
                    d = (d + 1) % nhull;
                }
            }
        }
        loop {
            let d_next = (d + 1) % nhull;
            if d_next == a {
                break;
            }
            let m_next = area4(hull, a, b, c, d_next);
            if m_next <= m {
                break;
            }
            d = d_next;
            m = m_next;
            res = [a, b, c, d];
            loop {
                let c_next = (c + 1) % nhull;
                if c_next == d {
                    break;
                }
                let m_next = area4(hull, a, b, c_next, d);
                if m_next <= m {
                    break;
                }
                c = c_next;
                m = m_next;
                res = [a, b, c, d];
            }
            loop {
                let b_next = (b + 1) % nhull;
                if b_next == c {
                    break;
                }
                let m_next = area4(hull, a, b_next, c, d);
                if m_next <= m {
                    break;
                }
                b = b_next;
                m = m_next;
                res = [a, b, c, d];
            }
        }
        a += 1;
    }
    res
}

/// The normal of the plane through the face edge (v1, v2) perpendicular
/// to the face (normal `n`).
fn plane_normal(v1: V3, v2: V3, n: V3) -> V3 {
    let v3 = add(v1, n);
    let mut res = cross(sub(v2, v1), sub(v3, v1));
    normalize(&mut res);
    res
}

fn halfspace(a: V3, n: V3, p: V3) -> bool {
    let diff = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    dot(diff, n) > -MINVAL
}

/// The witness points of clipped vertex `v` on the face through `p` with
/// normal `n`, and their distance.
fn witness_on_face(v: V3, p: V3, n: V3, dir: V3) -> (V3, V3, f64) {
    let d = [v[0] - p[0], v[1] - p[1], v[2] - p[2]];
    let dn = dot(d, n);
    let w1 = add_scl(v, n, -dn);
    let dist = -dn * dot(n, dir);
    let w2 = add_scl(w1, dir, -dist);
    (w1, w2, dist)
}

/// Where the segment PQ crosses the plane (p, pn), clamped to [0, 1];
/// `MAXVAL` when parallel.
fn plane_intersect(p: V3, pn: V3, pp: V3, q: V3) -> f64 {
    let dist_p = dot(sub(pp, p), pn);
    let dist_q = dot(sub(q, p), pn);
    let denom = dist_p - dist_q;
    if denom == 0.0 {
        return MAXVAL;
    }
    let t = dist_p / denom;
    if t < 0.0 {
        0.0
    } else if t > 1.0 {
        1.0
    } else {
        t
    }
}

/// Drops the vertices farther than `margin` from the face.
fn prune_margin(verts: &mut Vec<V3>, face1: V3, n: V3, margin: f64) {
    verts.retain(|v| dot(sub(*v, face1), n) <= margin);
}

/// Clips a two-vertex edge against a convex polygon (or a plane, for an
/// empty `face1` whose point is `face1_pt`); returns the contacts written.
#[allow(clippy::too_many_arguments)]
fn edge_clip(
    x1: &mut [V3],
    x2: &mut [V3],
    dist: &mut [f64],
    nconmax: usize,
    face1: &[V3],
    face1_pt: V3,
    edge: &[V3],
    n: V3,
    dir: V3,
    margin: f64,
) -> usize {
    let nface1 = face1.len();
    if nface1 != 0 && nface1 < 3 {
        return 0;
    }
    let mut clipped = [edge[0], edge[1]];
    for i in 0..nface1 {
        let p = face1[i];
        let q = face1[if i + 1 < nface1 { i + 1 } else { 0 }];
        let pn = plane_normal(p, q, n);
        let inside1 = halfspace(p, pn, clipped[0]);
        let inside2 = halfspace(p, pn, clipped[1]);
        if !inside1 && !inside2 {
            return 0;
        }
        if inside1 && inside2 {
            continue;
        }
        // The outside endpoint moves to the clipping edge.
        let t = plane_intersect(p, pn, clipped[0], clipped[1]);
        if t != MAXVAL {
            let pq = sub(clipped[1], clipped[0]);
            let r = add_scl(clipped[0], pq, t);
            if inside1 {
                clipped[1] = r;
            } else {
                clipped[0] = r;
            }
        }
    }
    let mut kept = clipped.to_vec();
    prune_margin(&mut kept, face1_pt, n, margin);

    // Coincident endpoints are one contact.
    if kept.len() == 2 {
        let s0 = dot(kept[0], kept[0]);
        let s1 = dot(kept[1], kept[1]);
        let diff = sub(edge[1], edge[0]);
        let len2 = dot(diff, diff);
        let mut scale2 = if s0 > s1 { s0 } else { s1 };
        scale2 = if scale2 > len2 { scale2 } else { len2 };
        let diff = sub(kept[1], kept[0]);
        if dot(diff, diff) <= CLIPTOL2 * scale2 {
            kept.truncate(1);
        }
    }
    let nclipped = kept.len().min(nconmax);
    for i in 0..nclipped {
        let (w1, w2, d) = witness_on_face(kept[i], face1_pt, n, dir);
        x1[i] = w1;
        x2[i] = w2;
        dist[i] = d;
    }
    nclipped
}

/// Clips polygon `face2` against polygon `face1` (Sutherland-Hodgman);
/// returns the contacts written.
#[allow(clippy::too_many_arguments)]
fn polygon_clip(
    x1: &mut [V3],
    x2: &mut [V3],
    dist: &mut [f64],
    nconmax: usize,
    face1: &[V3],
    face1_pt: V3,
    face2: &[V3],
    n: V3,
    dir: V3,
    margin: f64,
) -> usize {
    let nface1 = face1.len();
    if nface1 != 0 && nface1 < 3 {
        return 0;
    }
    let pn: Vec<V3> = (0..nface1)
        .map(|i| plane_normal(face1[i], face1[if i + 1 < nface1 { i + 1 } else { 0 }], n))
        .collect();
    let mut polygon: Vec<V3> = face2.to_vec();
    let mut clipped: Vec<V3> = Vec::with_capacity(2 * polygon.len() + 2);
    for e in 0..nface1 {
        let npolygon = polygon.len();
        for i in 0..npolygon {
            let p = polygon[i];
            let q = if i < npolygon - 1 {
                polygon[i + 1]
            } else {
                polygon[0]
            };
            let inside1 = halfspace(face1[e], pn[e], p);
            let inside2 = halfspace(face1[e], pn[e], q);
            if !inside1 && !inside2 {
                continue;
            }
            if inside1 && inside2 {
                clipped.push(q);
                continue;
            }
            // A new vertex where PQ crosses the clipping edge.
            let t = plane_intersect(face1[e], pn[e], p, q);
            if if inside1 {
                t > 0.0 && t <= 1.0
            } else {
                t >= 0.0 && t < 1.0
            } {
                clipped.push(add_scl(p, sub(q, p), t));
            }
            if inside2 {
                clipped.push(q);
            }
        }
        std::mem::swap(&mut polygon, &mut clipped);
        clipped.clear();
    }
    prune_margin(&mut polygon, face1_pt, n, margin);
    if polygon.is_empty() {
        return 0;
    }
    if nconmax < 5 && polygon.len() > 4 {
        let idx = hull4(&polygon);
        for i in 0..4 {
            let (w1, w2, d) = witness_on_face(polygon[idx[i]], face1_pt, n, dir);
            x1[i] = w1;
            x2[i] = w2;
            dist[i] = d;
        }
        return 4;
    }
    let npolygon = polygon.len().min(nconmax);
    for i in 0..npolygon {
        let (w1, w2, d) = witness_on_face(polygon[i], face1_pt, n, dir);
        x1[i] = w1;
        x2[i] = w2;
        dist[i] = d;
    }
    npolygon
}

/// `mat * (l1, l2, l3) + pos`.
fn globalcoord(mat: &M3, pos: Option<V3>, l1: f64, l2: f64, l3: f64) -> V3 {
    let mut r = [
        mat[0] * l1 + mat[1] * l2 + mat[2] * l3,
        mat[3] * l1 + mat[4] * l2 + mat[5] * l3,
        mat[6] * l1 + mat[7] * l2 + mat[8] * l3,
    ];
    if let Some(p) = pos {
        r[0] += p[0];
        r[1] += p[1];
        r[2] += p[2];
    }
    r
}

/// Up to two members common to both lists.
fn intersect(arr1: &[usize], arr2: &[usize]) -> Vec<usize> {
    let mut res = Vec::with_capacity(2);
    for &a in arr1 {
        for &b in arr2 {
            if a == b {
                res.push(a);
                if res.len() == 2 {
                    return res;
                }
            }
        }
    }
    res
}

/// The normals (global) and indices of the mesh polygons that hold all
/// the given vertices.
fn mesh_normals(dim: usize, obj: &Obj, vi: [i32; 3]) -> (Vec<V3>, Vec<usize>) {
    let mesh = obj.mesh.expect("mesh geom without mesh");
    let (v1, v2, v3) = (vi[0] as usize, vi[1] as usize, vi[2] as usize);
    let g = |i: usize| {
        let nrm = mesh.polynormal[i];
        globalcoord(&obj.mat, None, nrm[0], nrm[1], nrm[2])
    };
    match dim {
        3 => {
            let edgeset = intersect(&mesh.polymap[v1], &mesh.polymap[v2]);
            if edgeset.is_empty() {
                return (vec![], vec![]);
            }
            let faceset = intersect(&edgeset, &mesh.polymap[v3]);
            if faceset.is_empty() {
                return (vec![], vec![]);
            }
            (vec![g(faceset[0])], vec![faceset[0]])
        }
        2 => {
            let edgeset = intersect(&mesh.polymap[v1], &mesh.polymap[v2]);
            (edgeset.iter().map(|&i| g(i)).collect(), edgeset)
        }
        1 => {
            let set = mesh.polymap[v1].clone();
            (set.iter().map(|&i| g(i)).collect(), set)
        }
        _ => (vec![], vec![]),
    }
}

/// The unit directions of the mesh edges at the simplex (one for an edge,
/// one per polygon for a vertex) and their far ends; `v` gets the
/// simplex's global vertices.
fn mesh_edge_normals(dim: usize, obj: &Obj, v: &mut [V3; 3], vi: [i32; 3]) -> (Vec<V3>, Vec<V3>) {
    let mesh = obj.mesh.expect("mesh geom without mesh");
    let (v1i, v2i) = (vi[0] as usize, vi[1] as usize);
    let gv = |i: usize| {
        let p = mesh.vert[i];
        globalcoord(
            &obj.mat,
            Some(obj.pos),
            p[0] as f64,
            p[1] as f64,
            p[2] as f64,
        )
    };
    v[0] = gv(v1i);
    if dim == 2 {
        v[1] = gv(v2i);
        let mut res = sub(v[1], v[0]);
        normalize(&mut res);
        return (vec![res], vec![v[1]]);
    }
    if dim == 1 {
        let polys = &mesh.polymap[v1i];
        let mut res = vec![[0.0; 3]; polys.len()];
        let mut endverts = vec![[0.0; 3]; polys.len()];
        for (i, &idx) in polys.iter().enumerate() {
            let pv = &mesh.polyvert[idx];
            let nvert = pv.len();
            // The vertex before v1 in the polygon makes the edge.
            for j in 0..nvert {
                if pv[j] == v1i {
                    let k = if j == 0 { nvert - 1 } else { j - 1 };
                    endverts[i] = gv(pv[k]);
                    res[i] = sub(endverts[i], v[0]);
                    normalize(&mut res[i]);
                    break;
                }
            }
        }
        return (res, endverts);
    }
    (vec![], vec![])
}

fn cylinder_normals(dim: usize, obj: &Obj, vi: [i32; 3]) -> (Vec<V3>, Vec<usize>) {
    if dim == 1 {
        let z = if vi[0] != 0 { -1.0 } else { 1.0 };
        return (
            vec![globalcoord(&obj.mat, None, 0.0, 0.0, z)],
            vec![vi[0] as usize],
        );
    }
    (vec![], vec![])
}

/// The box face whose normal is close to `n`.
fn box_normals2(mat: &M3, n: V3) -> (Vec<V3>, Vec<usize>) {
    const NORMALS: [V3; 6] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let mut local_n = [
        mat[0] * n[0] + mat[3] * n[1] + mat[6] * n[2],
        mat[1] * n[0] + mat[4] * n[1] + mat[7] * n[2],
        mat[2] * n[0] + mat[5] * n[1] + mat[8] * n[2],
    ];
    local_n = scl(local_n, 1.0 / dot(local_n, local_n).sqrt());
    for (i, nrm) in NORMALS.iter().enumerate() {
        if dot(local_n, *nrm) > FACE_TOL {
            return (
                vec![globalcoord(mat, None, nrm[0], nrm[1], nrm[2])],
                vec![i],
            );
        }
    }
    (vec![], vec![])
}

/// The box faces that hold all the given corners.
fn box_normals(dim: usize, obj: &Obj, vi: [i32; 3], dir: V3) -> (Vec<V3>, Vec<usize>) {
    let (v1, v2, v3) = (vi[0], vi[1], vi[2]);
    let mat = &obj.mat;
    let b = |c: bool| c as i32;
    if dim == 3 {
        let ax = |m: i32| {
            b(v1 & m != 0 && v2 & m != 0 && v3 & m != 0)
                - b(v1 & m == 0 && v2 & m == 0 && v3 & m == 0)
        };
        let (x, y, z) = (ax(1), ax(2), ax(4));
        let res = globalcoord(mat, None, x as f64, y as f64, z as f64);
        let sgn = x + y + z;
        let mut resind = Vec::new();
        if x != 0 {
            resind.push(0);
        }
        if y != 0 {
            resind.push(2);
        }
        if z != 0 {
            resind.push(4);
        }
        if resind.len() == 1 {
            if sgn == -1 {
                resind[0] += 1;
            }
            return (vec![res], resind);
        }
        return box_normals2(mat, dir);
    }
    // An edge (two faces), a face diagonal (one) or a space diagonal.
    if dim == 2 {
        let ax = |m: i32| b(v1 & m != 0 && v2 & m != 0) - b(v1 & m == 0 && v2 & m == 0);
        let (x, y, z) = (ax(1), ax(2), ax(4));
        let mut res = Vec::new();
        let mut resind = Vec::new();
        if x != 0 {
            res.push(globalcoord(mat, None, x as f64, 0.0, 0.0));
            resind.push(if x > 0 { 0 } else { 1 });
        }
        if y != 0 {
            res.push(globalcoord(mat, None, 0.0, y as f64, 0.0));
            resind.push(if y > 0 { 2 } else { 3 });
        }
        if z != 0 {
            res.push(globalcoord(mat, None, 0.0, 0.0, z as f64));
            resind.push(if z > 0 { 4 } else { 5 });
        }
        if !res.is_empty() {
            return (res, resind);
        }
        return box_normals2(mat, dir);
    }
    if dim == 1 {
        let x = if v1 & 1 != 0 { 1.0 } else { -1.0 };
        let y = if v1 & 2 != 0 { 1.0 } else { -1.0 };
        let z = if v1 & 4 != 0 { 1.0 } else { -1.0 };
        return (
            vec![
                globalcoord(mat, None, x, 0.0, 0.0),
                globalcoord(mat, None, 0.0, y, 0.0),
                globalcoord(mat, None, 0.0, 0.0, z),
            ],
            vec![
                if x > 0.0 { 0 } else { 1 },
                if y > 0.0 { 2 } else { 3 },
                if z > 0.0 { 4 } else { 5 },
            ],
        );
    }
    (vec![], vec![])
}

fn box_edge_normals(dim: usize, obj: &Obj, v: &mut [V3; 3], vi: [i32; 3]) -> (Vec<V3>, Vec<V3>) {
    let (v1i, v2i) = (vi[0], vi[1]);
    let (mat, pos, size) = (&obj.mat, Some(obj.pos), obj.size);
    let x = if v1i & 1 != 0 { size[0] } else { -size[0] };
    let y = if v1i & 2 != 0 { size[1] } else { -size[1] };
    let z = if v1i & 4 != 0 { size[2] } else { -size[2] };
    v[0] = globalcoord(mat, pos, x, y, z);
    if dim == 2 {
        let x2 = if v2i & 1 != 0 { size[0] } else { -size[0] };
        let y2 = if v2i & 2 != 0 { size[1] } else { -size[1] };
        let z2 = if v2i & 4 != 0 { size[2] } else { -size[2] };
        v[1] = globalcoord(mat, pos, x2, y2, z2);
        let mut res = sub(v[1], v[0]);
        normalize(&mut res);
        return (vec![res], vec![v[1]]);
    }
    if dim == 1 {
        let ends = vec![
            globalcoord(mat, pos, -x, y, z),
            globalcoord(mat, pos, x, -y, z),
            globalcoord(mat, pos, x, y, -z),
        ];
        let res = ends
            .iter()
            .map(|e| {
                let mut r = sub(*e, v[0]);
                normalize(&mut r);
                r
            })
            .collect();
        return (res, ends);
    }
    (vec![], vec![])
}

/// The cylinder's edge parallel to its axis that faces a face of the
/// other geom (normal `normal`); empty when the face is a cap's.
fn cylinder_edge(obj: &Obj, normal: V3) -> Vec<V3> {
    let radius = obj.size[0];
    let halflen = obj.size[1];
    let axis = [obj.mat[2], obj.mat[5], obj.mat[8]];
    let proj = add_scl(normal, axis, -dot(normal, axis));
    let n = norm(proj);
    if n < MINVAL {
        return vec![];
    }
    let s = -radius / n;
    let center = add_scl(obj.pos, proj, s);
    vec![
        add_scl(center, axis, -halflen),
        add_scl(center, axis, halflen),
    ]
}

/// The capsule's axis moved by its radius onto the surface facing the
/// other geom's face.
fn capsule_edge(obj: &Obj, normal: V3) -> Vec<V3> {
    let radius = obj.size[0];
    let halflen = obj.size[1];
    let axis = [obj.mat[2], obj.mat[5], obj.mat[8]];
    let center = add_scl(obj.pos, normal, -radius);
    vec![
        add_scl(center, axis, -halflen),
        add_scl(center, axis, halflen),
    ]
}

/// A cylinder cap (0 top, 1 bottom) as a 16-gon.
fn cylinder_face(obj: &Obj, idx: usize) -> Vec<V3> {
    const COS_16: [f64; 16] = [
        1.000000000000000,
        0.923879532511287,
        0.707106781186548,
        0.382683432365090,
        0.000000000000000,
        -0.382683432365090,
        -0.707106781186547,
        -0.923879532511287,
        -1.000000000000000,
        -0.923879532511287,
        -0.707106781186548,
        -0.382683432365090,
        0.000000000000000,
        0.382683432365090,
        0.707106781186547,
        0.923879532511287,
    ];
    const SIN_16: [f64; 16] = [
        0.000000000000000,
        0.382683432365090,
        0.707106781186547,
        0.923879532511287,
        1.000000000000000,
        0.923879532511287,
        0.707106781186548,
        0.382683432365090,
        0.000000000000000,
        -0.382683432365090,
        -0.707106781186547,
        -0.923879532511287,
        -1.000000000000000,
        -0.923879532511287,
        -0.707106781186548,
        -0.382683432365090,
    ];
    let r = obj.size[0];
    let sgn = if idx != 0 { -1.0 } else { 1.0 };
    let hz = sgn * obj.size[1];
    (0..16)
        .map(|i| {
            let x = COS_16[i] * r;
            let y = -SIN_16[i] * r * sgn;
            globalcoord(&obj.mat, Some(obj.pos), x, y, hz)
        })
        .collect()
}

fn box_face(obj: &Obj, idx: usize) -> Vec<V3> {
    let s = obj.size;
    let g = |x: f64, y: f64, z: f64| globalcoord(&obj.mat, Some(obj.pos), x, y, z);
    match idx {
        0 => vec![
            g(s[0], s[1], s[2]),
            g(s[0], s[1], -s[2]),
            g(s[0], -s[1], -s[2]),
            g(s[0], -s[1], s[2]),
        ],
        1 => vec![
            g(-s[0], s[1], -s[2]),
            g(-s[0], s[1], s[2]),
            g(-s[0], -s[1], s[2]),
            g(-s[0], -s[1], -s[2]),
        ],
        2 => vec![
            g(-s[0], s[1], -s[2]),
            g(s[0], s[1], -s[2]),
            g(s[0], s[1], s[2]),
            g(-s[0], s[1], s[2]),
        ],
        3 => vec![
            g(-s[0], -s[1], s[2]),
            g(s[0], -s[1], s[2]),
            g(s[0], -s[1], -s[2]),
            g(-s[0], -s[1], -s[2]),
        ],
        4 => vec![
            g(-s[0], s[1], s[2]),
            g(s[0], s[1], s[2]),
            g(s[0], -s[1], s[2]),
            g(-s[0], -s[1], s[2]),
        ],
        5 => vec![
            g(s[0], s[1], -s[2]),
            g(-s[0], s[1], -s[2]),
            g(-s[0], -s[1], -s[2]),
            g(s[0], -s[1], -s[2]),
        ],
        _ => vec![],
    }
}

/// A mesh polygon's global vertices, in reverse order.
fn mesh_face(obj: &Obj, idx: usize) -> Vec<V3> {
    let mesh = obj.mesh.expect("mesh geom without mesh");
    mesh.polyvert[idx]
        .iter()
        .rev()
        .map(|&i| {
            let v = mesh.vert[i];
            globalcoord(
                &obj.mat,
                Some(obj.pos),
                v[0] as f64,
                v[1] as f64,
                v[2] as f64,
            )
        })
        .collect()
}

/// The top or bottom face of a height-field prism, when the simplex lies
/// in one; side walls fall back to a single contact.
fn hfield_normals(dim: usize, obj: &Obj, vi: [i32; 3]) -> (Vec<V3>, Vec<usize>) {
    let (mut top, mut bottom) = (true, true);
    for &i in vi.iter().take(dim) {
        if !(3..=5).contains(&i) {
            top = false;
        }
        if !(0..=2).contains(&i) {
            bottom = false;
        }
    }
    if top {
        let e1 = sub(obj.prism[4], obj.prism[3]);
        let e2 = sub(obj.prism[5], obj.prism[3]);
        let mut local = cross(e1, e2);
        normalize(&mut local);
        return (
            vec![globalcoord(&obj.mat, None, local[0], local[1], local[2])],
            vec![0],
        );
    }
    if bottom {
        return (vec![globalcoord(&obj.mat, None, 0.0, 0.0, -1.0)], vec![1]);
    }
    (vec![], vec![])
}

fn hfield_edge_normals(dim: usize, obj: &Obj, v: &mut [V3; 3], vi: [i32; 3]) -> (Vec<V3>, Vec<V3>) {
    let v1i = vi[0];
    if !(0..=5).contains(&v1i) {
        return (vec![], vec![]);
    }
    let base = if v1i >= 3 { 3 } else { 0 };
    let g = |k: i32| {
        let p = obj.prism[k as usize];
        globalcoord(&obj.mat, Some(obj.pos), p[0], p[1], p[2])
    };
    v[0] = g(v1i);
    if dim == 2 {
        let v2i = vi[1];
        if v2i < base || v2i > base + 2 || v2i == v1i {
            return (vec![], vec![]);
        }
        v[1] = g(v2i);
        let mut res = sub(v[1], v[0]);
        normalize(&mut res);
        return (vec![res], vec![v[1]]);
    }
    if dim == 1 {
        let mut res = Vec::new();
        let mut ends = Vec::new();
        for k in base..base + 3 {
            if k == v1i {
                continue;
            }
            let e = g(k);
            let mut r = sub(e, v[0]);
            normalize(&mut r);
            ends.push(e);
            res.push(r);
        }
        return (res, ends);
    }
    (vec![], vec![])
}

fn hfield_face(obj: &Obj, ind: usize) -> Vec<V3> {
    let g = |k: usize| {
        let p = obj.prism[k];
        globalcoord(&obj.mat, Some(obj.pos), p[0], p[1], p[2])
    };
    match ind {
        0 => vec![g(3), g(5), g(4)],
        1 => vec![g(0), g(1), g(2)],
        _ => vec![],
    }
}

/// The pair of normals most opposed (beyond `face_tol`), the first
/// facing against `dir` and the second along it.
fn aligned_faces(v: &[V3], w: &[V3], dir: V3, face_tol: f64) -> Option<[usize; 2]> {
    let mut found = None;
    let mut best = -face_tol;
    let dir_tol = EDGE_TOL * norm(dir);
    for (i, vi) in v.iter().enumerate() {
        if dot(*vi, dir) >= -dir_tol {
            continue;
        }
        for (j, wj) in w.iter().enumerate() {
            if dot(*wj, dir) <= dir_tol {
                continue;
            }
            let tmp = dot(*vi, *wj);
            if tmp < best {
                best = tmp;
                found = Some([i, j]);
            }
        }
    }
    found
}

/// The face most along `dir` that has an edge lying in it: (edge, face).
fn aligned_face_edge(edge: &[V3], face: &[V3], dir: V3, face_tol: f64) -> Option<[usize; 2]> {
    let dir_tol = face_tol * norm(dir);
    let mut best = if dir_tol > MINVAL { dir_tol } else { MINVAL };
    let mut found = None;
    for (i, f) in face.iter().enumerate() {
        let d = dot(*f, dir);
        if d <= best {
            continue;
        }
        for (j, e) in edge.iter().enumerate() {
            if dot(*e, *f).abs() < EDGE_TOL {
                best = d;
                found = Some([j, i]);
                break;
            }
        }
    }
    found
}

/// How many distinct vertices the simplex has, reordering them if needed.
fn simplex_dim(vi: &mut [i32; 3], v: &mut [V3; 3]) -> usize {
    if vi[0] != vi[1] {
        return if vi[2] == vi[0] || vi[2] == vi[1] {
            2
        } else {
            3
        };
    }
    if vi[0] != vi[2] {
        vi[1] = vi[2];
        v[1] = v[2];
        return 2;
    }
    1
}

/// Moves contacts out by the margins along `n`.
fn inflate(
    nx: usize,
    x1: &mut [V3],
    x2: &mut [V3],
    dist: &mut [f64],
    margin1: f64,
    margin2: f64,
    n: V3,
) {
    if margin1 == 0.0 && margin2 == 0.0 {
        return;
    }
    for i in 0..nx {
        if margin1 != 0.0 {
            x1[i] = add_scl(x1[i], n, margin1);
        }
        if margin2 != 0.0 {
            x2[i] = add_scl(x2[i], n, -margin2);
        }
        dist[i] -= margin1 + margin2;
    }
}

/// A geom's type for face recovery; a flex element has none.
fn face_type(o: &Obj) -> Option<GeomType> {
    if o.kind == Kind::Flex {
        None
    } else {
        Some(o.ty)
    }
}

fn geom_normals(o: &Obj, dim: usize, vi: [i32; 3], dir: V3) -> (Vec<V3>, Vec<usize>) {
    match face_type(o) {
        Some(GeomType::Box) => box_normals(dim, o, vi, dir),
        Some(GeomType::Mesh) => mesh_normals(dim, o, vi),
        Some(GeomType::HField) => hfield_normals(dim, o, vi),
        Some(GeomType::Cylinder) => cylinder_normals(dim, o, vi),
        Some(GeomType::Plane) => (vec![[o.mat[2], o.mat[5], o.mat[8]]], vec![0]),
        _ => (vec![], vec![]),
    }
}

fn geom_edge_normals(o: &Obj, dim: usize, v: &mut [V3; 3], vi: [i32; 3]) -> (Vec<V3>, Vec<V3>) {
    let axis = [o.mat[2], o.mat[5], o.mat[8]];
    match face_type(o) {
        Some(GeomType::Box) => box_edge_normals(dim, o, v, vi),
        Some(GeomType::Mesh) => mesh_edge_normals(dim, o, v, vi),
        Some(GeomType::HField) => hfield_edge_normals(dim, o, v, vi),
        Some(GeomType::Cylinder) => {
            if dim == 1 || dim == 2 {
                (vec![axis], vec![])
            } else {
                (vec![], vec![])
            }
        }
        Some(GeomType::Capsule) => (vec![axis], vec![]),
        _ => (vec![], vec![]),
    }
}

fn geom_face(o: &Obj, ind: usize) -> Vec<V3> {
    match face_type(o) {
        Some(GeomType::Box) => box_face(o, ind),
        Some(GeomType::Mesh) => mesh_face(o, ind),
        Some(GeomType::HField) => hfield_face(o, ind),
        Some(GeomType::Cylinder) => cylinder_face(o, ind),
        _ => vec![],
    }
}

/// `mjc_multicontact`: several contacts from the support vertices GJK or
/// EPA ended on, given one contact in `x1[0]`, `x2[0]`. Returns their
/// number; `normal_out`, when given, is the initial direction and is
/// updated.
pub fn multicontact(
    o1: &Obj,
    o2: &Obj,
    x1: &mut [V3],
    x2: &mut [V3],
    dist: &mut [f64],
    normal_out: Option<&mut V3>,
    nconmax: usize,
) -> usize {
    let (plane1, plane2) = (o1.is_plane(), o2.is_plane());
    if (!plane1 && o1.nsupp < 1) || (!plane2 && o2.nsupp < 1) {
        return 1;
    }
    let no_polys = |o: &Obj| {
        face_type(o) == Some(GeomType::Mesh) && o.mesh.is_none_or(|m| m.polyvert.is_empty())
    };
    if no_polys(o1) || no_polys(o2) {
        return 1;
    }

    let tri = |o: &Obj| {
        let s1 = if o.nsupp > 1 { 1 } else { 0 };
        let s2 = if o.nsupp > 2 { 2 } else { 0 };
        let mut vi = [o.suppind[0], o.suppind[s1], o.suppind[s2]];
        let mut v = [o.supp[0], o.supp[s1], o.supp[s2]];
        let n = simplex_dim(&mut vi, &mut v);
        (vi, v, n)
    };
    let (mut triface1i, mut triface1, mut nface1) = ([0i32; 3], [[0.0; 3]; 3], 3usize);
    let (mut triface2i, mut triface2, mut nface2) = ([0i32; 3], [[0.0; 3]; 3], 3usize);
    if !plane1 {
        (triface1i, triface1, nface1) = tri(o1);
    }
    if !plane2 {
        (triface2i, triface2, nface2) = tri(o2);
    }

    let (dir, dir_neg);
    if plane1 {
        dir_neg = [o1.mat[2], o1.mat[5], o1.mat[8]];
        dir = scl(dir_neg, -1.0);
    } else if plane2 {
        dir = [o2.mat[2], o2.mat[5], o2.mat[8]];
        dir_neg = scl(dir, -1.0);
    } else if let Some(n) = normal_out.as_deref() {
        dir_neg = *n;
        dir = scl(*n, -1.0);
    } else {
        dir = sub(x2[0], x1[0]);
        dir_neg = sub(x1[0], x2[0]);
    }

    // Every face each geom could be touching with.
    let (n1, idx1) = geom_normals(o1, nface1, triface1i, dir_neg);
    let (n2, idx2) = geom_normals(o2, nface2, triface2i, dir);
    let (nnorms1, nnorms2) = (n1.len(), n2.len());

    // Two faces against each other (planes need no tolerance), or an edge
    // of one lying in a face of the other.
    let (mut edgecon1, mut edgecon2) = (false, false);
    let face_tol = if plane1 || plane2 { 0.0 } else { FACE_TOL };
    let mut endverts: Vec<V3> = Vec::new();
    let res = match aligned_faces(&n1, &n2, dir, face_tol) {
        Some(r) => r,
        None => {
            let mut order = [1, 2];
            if (nface2 < nface1 || nnorms2 == 0) && nface2 < 3 && nnorms1 != 0 {
                order = [2, 1];
            }
            let mut res = None;
            for k in 0..2 {
                if order[k] == 1 && nface1 < 3 && nnorms2 != 0 {
                    let (edge, ends) = geom_edge_normals(o1, nface1, &mut triface1, triface1i);
                    endverts = ends;
                    if let Some(r) = aligned_face_edge(&edge, &n2, dir, face_tol) {
                        res = Some(r);
                        edgecon1 = true;
                        break;
                    }
                } else if order[k] == 2 && nface2 < 3 && nnorms1 != 0 {
                    let (edge, ends) = geom_edge_normals(o2, nface2, &mut triface2, triface2i);
                    endverts = ends;
                    if let Some(r) = aligned_face_edge(&edge, &n1, dir_neg, face_tol) {
                        res = Some(r);
                        edgecon2 = true;
                        break;
                    }
                }
            }
            match res {
                Some(r) => r,
                None => return 1,
            }
        }
    };
    let (i, j) = (res[0], res[1]);

    // The first geom's edge or face; a plane's is its point alone.
    let mut face1_pt = [0.0; 3];
    let face1: Vec<V3> = if edgecon1 {
        match face_type(o1) {
            Some(GeomType::Cylinder) => {
                let e = cylinder_edge(o1, n2[j]);
                if e.is_empty() {
                    return 1;
                }
                e
            }
            Some(GeomType::Capsule) => capsule_edge(o1, n2[j]),
            _ => vec![triface1[0], endverts[i]],
        }
    } else if plane1 {
        face1_pt = o1.pos;
        vec![]
    } else {
        geom_face(o1, if edgecon2 { idx1[j] } else { idx1[i] })
    };
    if let Some(p) = face1.first() {
        face1_pt = *p;
    }

    let mut face2_pt = [0.0; 3];
    let face2: Vec<V3> = if edgecon2 {
        match face_type(o2) {
            Some(GeomType::Cylinder) => {
                let e = cylinder_edge(o2, n1[j]);
                if e.is_empty() {
                    return 1;
                }
                e
            }
            Some(GeomType::Capsule) => capsule_edge(o2, n1[j]),
            _ => vec![triface2[0], endverts[i]],
        }
    } else if plane2 {
        face2_pt = o2.pos;
        vec![]
    } else {
        geom_face(o2, idx2[j])
    };
    if let Some(p) = face2.first() {
        face2_pt = *p;
    }

    // The direction for witness recovery and inflation, and the margins
    // not yet in the contacts.
    let margin1 = if o1.shape { o1.margin / 2.0 } else { 0.0 };
    let margin2 = if o2.shape { o2.margin / 2.0 } else { 0.0 };
    let margin = margin1 + margin2;
    let (wit_dir, normal, clip_n);
    let mut swap = false;
    if edgecon1 || plane2 {
        // The first is an edge or the second a plane: clip the first
        // against the second.
        wit_dir = scl(n2[j], -1.0);
        normal = wit_dir;
        swap = true;
        clip_n = n2[j];
    } else if edgecon2 || plane1 {
        let ind = if edgecon2 { j } else { i };
        wit_dir = scl(n1[ind], -1.0);
        normal = n1[ind];
        clip_n = n1[ind];
    } else {
        wit_dir = n2[j];
        normal = scl(n2[j], -1.0);
        clip_n = n1[i];
    }

    let nx = {
        let (cx1, cx2): (&mut [V3], &mut [V3]) = if swap {
            (&mut *x2, &mut *x1)
        } else {
            (&mut *x1, &mut *x2)
        };
        let (cf1, cf1_pt, cf2) = if swap {
            (&face2, face2_pt, &face1)
        } else {
            (&face1, face1_pt, &face2)
        };
        if cf2.len() == 2 {
            edge_clip(
                cx1, cx2, dist, nconmax, cf1, cf1_pt, cf2, clip_n, wit_dir, margin,
            )
        } else {
            polygon_clip(
                cx1, cx2, dist, nconmax, cf1, cf1_pt, cf2, clip_n, wit_dir, margin,
            )
        }
    };

    if nx > 0 {
        inflate(nx, x1, x2, dist, margin1, margin2, normal);
        if let Some(n) = normal_out {
            *n = normal;
        }
        return nx;
    }
    1
}

// ---- driver

/// General convex collision (`mjc_ccd`): the signed distance (the
/// smallest over the contacts), witness points in the status.
pub fn ccd(cfg: &Config, st: &mut Status, o1: &mut Obj, o2: &mut Obj) -> f64 {
    st.x1[0] = o1.center();
    st.x2[0] = o2.center();
    st.normal = [0.0; 3];
    st.gjk_iterations = 0;
    st.epa_status = EpaStatus::NoContact;
    st.tolerance = cfg.tolerance;
    st.max_iterations = cfg.max_iterations;
    st.max_contacts = cfg.max_contacts.min(MAXCONPAIR);
    st.dist_cutoff = cfg.dist_cutoff;

    // Spheres, capsules and margins: collide the shapes shrunk to their
    // cores, and inflate a shallow contact.
    let rounded =
        |o: &Obj| o.kind != Kind::Flex && matches!(o.ty, GeomType::Sphere | GeomType::Capsule);
    if rounded(o1) || rounded(o2) || (o1.shape && o2.shape && (o1.margin > 0.0 || o2.margin > 0.0))
    {
        let (k1, k2) = (o1.kind, o2.kind);
        let (margin1, margin2) = (o1.margin, o2.margin);
        let shrink = |o: &mut Obj| {
            let mut full = 0.0;
            if o.shape {
                full = o.margin / 2.0;
                o.margin = 0.0;
            }
            if o.kind != Kind::Flex && o.ty == GeomType::Sphere {
                full += o.size[0];
                o.kind = Kind::Point;
            } else if o.kind != Kind::Flex && o.ty == GeomType::Capsule {
                full += o.size[0];
                o.kind = Kind::Line;
            }
            full
        };
        let full1 = shrink(o1);
        let full2 = shrink(o2);
        st.dist_cutoff += full1 + full2;
        gjk(st, o1, o2);
        st.dist_cutoff = cfg.dist_cutoff;
        o1.margin = margin1;
        o2.margin = margin2;
        o1.kind = k1;
        o2.kind = k2;

        if st.dist[0] > st.tolerance {
            st.normal = sub(st.x2[0], st.x1[0]);
            normalize(&mut st.normal);
            let normal = st.normal;
            inflate(
                st.nx,
                &mut st.x1,
                &mut st.x2,
                &mut st.dist,
                full1,
                full2,
                normal,
            );
            if st.dist[0] > st.dist_cutoff {
                st.dist[0] = MAX_LIMIT;
            } else if cfg.max_contacts > 1 && st.dist[0] < 0.0 && o1.nsupp > 0 {
                st.nx = multicontact(
                    o1,
                    o2,
                    &mut st.x1,
                    &mut st.x2,
                    &mut st.dist,
                    Some(&mut st.normal),
                    st.max_contacts,
                );
                let mut min_dist = st.dist[0];
                for i in 1..st.nx {
                    if st.dist[i] < min_dist {
                        min_dist = st.dist[i];
                    }
                }
                return min_dist;
            }
            return st.dist[0];
        }
        if cfg.max_contacts == 0 {
            st.nx = 0;
            st.dist[0] = 0.0;
            return 0.0;
        }
        // Deep: start over on the full shapes.
        st.gjk_iterations = 0;
        st.x1[0] = o1.center();
        st.x2[0] = o2.center();
    }
    gjk(st, o1, o2);
    if cfg.max_contacts == 0 {
        return st.dist[0];
    }

    if st.dist[0] <= cfg.tolerance && o1.nsupp > 1 && !st.separated {
        let gjk_dist = st.dist[0];
        st.dist[0] = 0.0;
        let n = cfg.max_iterations;
        let mut pt = Polytope {
            verts: Vec::with_capacity(5 + n),
            faces: Vec::with_capacity(6 * n),
            maxfaces: 6 * n,
            center: [0.0; 3],
            map: Vec::with_capacity(6 * n),
            hz_indices: Vec::new(),
            hz_edges: Vec::new(),
            hz_nedges: 0,
            hz_max: 24 + n.saturating_sub(35),
            hz_w: [0.0; 3],
        };
        let ret = match o1.nsupp {
            2 => polytope2(&mut pt, st, o1, o2),
            3 => polytope3(&mut pt, st, o1, o2, true),
            _ => polytope4(&mut pt, st, o1, o2),
        };
        st.epa_status = ret;
        if ret == EpaStatus::Success {
            let face = epa(st, &mut pt, o1, o2);
            if cfg.max_contacts > 1 && face.is_some() {
                st.nx = multicontact(
                    o1,
                    o2,
                    &mut st.x1,
                    &mut st.x2,
                    &mut st.dist,
                    Some(&mut st.normal),
                    st.max_contacts,
                );
            }
            // A distance query EPA found no contact for keeps GJK's.
            if face.is_none() && cfg.dist_cutoff > 0.0 && st.epa_status == EpaStatus::NoContact {
                st.nx = 1;
                st.dist[0] = gjk_dist;
            }
        }
    }
    let mut min_dist = st.dist[0];
    for i in 1..st.nx {
        if st.dist[i] < min_dist {
            min_dist = st.dist[i];
        }
    }
    min_dist
}

impl Status {
    pub fn new() -> Self {
        Self {
            separated: false,
            dist: [0.0; MAXCONPAIR],
            x1: [[0.0; 3]; MAXCONPAIR],
            x2: [[0.0; 3]; MAXCONPAIR],
            normal: [0.0; 3],
            nx: 0,
            max_iterations: 0,
            tolerance: 0.0,
            max_contacts: 0,
            dist_cutoff: 0.0,
            gjk_iterations: 0,
            epa_status: EpaStatus::NoContact,
        }
    }
}

impl Default for Status {
    fn default() -> Self {
        Self::new()
    }
}

/// A contact the collider found: distance, position, normal from the
/// first object toward the second.
#[derive(Debug, Clone, Copy)]
pub struct Found {
    pub dist: f64,
    pub pos: V3,
    pub normal: V3,
}

/// `mjc_penetration` with native CCD: up to `ncon` contacts, each with the
/// pair's margin added back. For a height-field prism the one contact is
/// first checked against the field's surface (`mjc_hfieldCheckAndProject`)
/// and only then spread over a face; the flag is set when that check
/// rejected it, the uncorrected contact being returned all the same.
pub fn penetration<'a>(
    tolerance: f64,
    iterations: usize,
    o1: &mut Obj<'a>,
    o2: &mut Obj<'a>,
    ncon: usize,
    margin: f64,
) -> (Vec<Found>, bool) {
    let is_prism = o1.is_prism() || o2.is_prism();
    let cfg = Config {
        max_iterations: iterations,
        tolerance,
        max_contacts: if is_prism { 1 } else { ncon },
        dist_cutoff: 0.0,
    };
    let mut st = Status::new();
    let dist = ccd(&cfg, &mut st, o1, o2);
    let mut out = Vec::new();
    let mut rejected = false;
    if dist < 0.0 {
        if is_prism && st.nx > 0 {
            let (x1, x2) = (&mut st.x1[0], &mut st.x2[0]);
            if !super::nonconvex::hfield_check_and_project(
                o1,
                o2,
                x1,
                x2,
                &mut st.dist[0],
                Some(&mut st.normal),
                cfg.tolerance,
            ) {
                rejected = true;
                st.nx = 1;
            } else if ncon > 1 && o1.nsupp > 0 && o2.nsupp > 0 {
                st.nx = multicontact(
                    o1,
                    o2,
                    &mut st.x1,
                    &mut st.x2,
                    &mut st.dist,
                    Some(&mut st.normal),
                    ncon,
                );
            }
        }
        for i in 0..st.nx {
            let p = add(st.x1[i], st.x2[i]);
            out.push(Found {
                dist: margin + st.dist[i],
                pos: scl(p, 0.5),
                normal: st.normal,
            });
        }
    }
    (out, rejected)
}

/// GJK alone from the points given (`mjc_gjk`): the distance, 0 when the
/// objects overlap, and the nearest points.
pub fn warm_distance(
    o1: &mut Obj,
    o2: &mut Obj,
    x1: &mut V3,
    x2: &mut V3,
    cutoff: f64,
    tolerance: f64,
    iterations: usize,
) -> f64 {
    let mut st = Status::new();
    st.x1[0] = *x1;
    st.x2[0] = *x2;
    st.dist_cutoff = cutoff;
    st.tolerance = tolerance;
    st.max_iterations = iterations;
    gjk(&mut st, o1, o2);
    *x1 = st.x1[0];
    *x2 = st.x2[0];
    st.dist[0]
}

/// The distance between two objects up to `cutoff` (`mj_geomDistance`'s
/// convex path), with the nearest points.
pub fn distance(
    tolerance: f64,
    iterations: usize,
    o1: &mut Obj,
    o2: &mut Obj,
    cutoff: f64,
) -> (f64, V3, V3) {
    let cfg = Config {
        max_iterations: iterations,
        tolerance,
        max_contacts: 1,
        dist_cutoff: cutoff,
    };
    let mut st = Status::new();
    let dist = ccd(&cfg, &mut st, o1, o2);
    (dist, st.x1[0], st.x2[0])
}

/// The distance from a point to a convex geom up to `cutoff` (`mjc_gjk`),
/// with the geom's nearest point.
pub fn point_distance(
    tolerance: f64,
    iterations: usize,
    x: V3,
    geom: &super::model::Geom,
    pos: V3,
    mat: M3,
    cutoff: f64,
) -> (f64, V3) {
    let mut st = Status::new();
    st.max_iterations = iterations;
    st.tolerance = tolerance;
    st.dist_cutoff = cutoff;
    st.x1[0] = x;
    st.x2[0] = pos;
    let mut o1 = Obj::flex(Vec::new(), x, 0.0, 0.0);
    o1.kind = Kind::Point;
    let mut o2 = Obj::new(geom.ty, geom.size, pos, mat, 0.0, geom.mesh.as_deref());
    gjk(&mut st, &mut o1, &mut o2);
    (st.dist[0], st.x2[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    const I: M3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

    /// Two overlapping spheres: depth and normal exactly.
    #[test]
    fn spheres_overlap() {
        let mut a = Obj::new(GeomType::Sphere, [0.5, 0.0, 0.0], [0.0; 3], I, 0.0, None);
        let mut b = Obj::new(
            GeomType::Sphere,
            [0.5, 0.0, 0.0],
            [0.8, 0.0, 0.0],
            I,
            0.0,
            None,
        );
        let (c, _) = penetration(1e-6, 35, &mut a, &mut b, 1, 0.0);
        assert_eq!(c.len(), 1);
        assert!((c[0].dist + 0.2).abs() < 1e-9, "{:?}", c[0]);
        assert!((c[0].normal[0] - 1.0).abs() < 1e-9);
    }

    /// A face-face pair of boxes, clipped, gives four contacts.
    #[test]
    fn box_on_box_face_gives_four() {
        let mut a = Obj::new(GeomType::Box, [1.0, 1.0, 0.5], [0.0; 3], I, 0.0, None);
        let mut b = Obj::new(
            GeomType::Box,
            [0.3, 0.3, 0.3],
            [0.1, 0.05, 0.79],
            I,
            0.0,
            None,
        );
        let (c, _) = penetration(1e-6, 35, &mut a, &mut b, 4, 0.0);
        assert_eq!(c.len(), 4, "{c:?}");
        for x in &c {
            assert!((x.dist + 0.01).abs() < 1e-9, "{x:?}");
            assert!((x.normal[2] - 1.0).abs() < 1e-9);
        }
    }

    /// Separated objects: no contact, distance right.
    #[test]
    fn separated_distance() {
        let mut a = Obj::new(GeomType::Box, [0.5, 0.5, 0.5], [0.0; 3], I, 0.0, None);
        let mut b = Obj::new(
            GeomType::Ellipsoid,
            [0.2, 0.3, 0.4],
            [1.0, 0.0, 0.0],
            I,
            0.0,
            None,
        );
        assert!(penetration(1e-6, 35, &mut a, &mut b, 1, 0.0).0.is_empty());
        let (d, _, _) = distance(1e-6, 35, &mut a, &mut b, 10.0);
        assert!((d - 0.3).abs() < 1e-5, "{d}");
    }
}
