//! MuJoCo's native convex collider, as `engine_collision_gjk.c` and the
//! CCD half of `engine_collision_convex.c` write it: support functions
//! per geom type (meshes searched or hill-climbed, warm-started from the
//! last vertex), GJK with the Montanari sub-distance algorithm, EPA on a
//! polytope seeded from GJK's simplex, the polygon clipping that recovers
//! several contacts between flat faces, and the drivers around them —
//! `mjc_Convex` (with its perturbed second looks), `mjc_PlaneConvex` and
//! `mjc_ConvexHField`.

use super::math::*;
use super::mesh::MeshData;
use super::model::GeomType;

const MAX_LIMIT: f64 = f64::MAX;
const MINVAL2: f64 = MINVAL * MINVAL;
const MAXVAL: f64 = 1e10;
const MAXVAL2: f64 = MAXVAL * MAXVAL;
const MINDIST2: f64 = MINVAL2;
const MINDIST3: f64 = MINVAL2;
const MINDIST4: f64 = MINVAL2;
const MINEPATOL: f64 = MINVAL;
/// Cosine of 1.6e-3: two faces this aligned are parallel.
const FACE_TOL: f64 = 0.99999872;
/// Sine of 1.6e-3: an edge this aligned lies along a face.
const EDGE_TOL: f64 = 0.00159999931;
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
}

/// A convex object for the collider (`mjCCDObj`).
#[derive(Clone)]
pub struct Obj<'a> {
    pub ty: GeomType,
    kind: Kind,
    pub margin: f64,
    pub size: [f64; 4],
    pub pos: V3,
    pub mat: M3,
    /// The last support vertex (box corner or mesh vertex), -1 for none.
    pub vertindex: i32,
    /// The last hill-climbing vertex (hull index), -1 for none.
    pub meshindex: i32,
    pub mesh: Option<&'a MeshData>,
    /// A height-field cell's prism: three bottom, three top vertices.
    pub prism: [V3; 6],
    /// A flex element's (or vertex's) points and the flex's radius.
    pub flex_pts: Vec<V3>,
    pub flex_radius: f64,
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
            GeomType::Plane => Kind::Point,
        };
        Self {
            ty,
            kind,
            margin,
            size: [size[0], size[1], size[2], 0.0],
            pos,
            mat,
            vertindex: -1,
            meshindex: -1,
            mesh,
            prism: [[0.0; 3]; 6],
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
            margin,
            size: [0.0; 4],
            pos: center,
            mat: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            vertindex: -1,
            meshindex: -1,
            mesh: None,
            prism: [[0.0; 3]; 6],
            flex_pts: pts,
            flex_radius: radius,
        }
    }

    /// `mjc_center`.
    fn center(&self) -> V3 {
        if self.ty == GeomType::HField {
            let mut res = [0.0; 3];
            for p in &self.prism {
                res = add(res, *p);
            }
            return scl(res, 1.0 / 6.0);
        }
        self.pos
    }

    /// The object's farthest point along unit `dir`, without margin.
    pub fn support(&mut self, dir: V3) -> V3 {
        let (mat, pos) = (&self.mat, self.pos);
        match self.kind {
            Kind::Point => pos,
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
                self.vertindex = imax as i32;
                add(mat_vec(mat, verts[imax].map(f64::from)), pos)
            }
            Kind::Hillclimb => {
                let mesh = self.mesh.expect("mesh geom without mesh");
                let g = mesh.graph.as_ref().unwrap();
                let verts = &mesh.vert;
                let l = mat_t_vec(mat, dir);
                let c = |x: f64| (x > 0.4) as usize + 1 - (x < -0.4) as usize;
                let grid = mesh.extrema[c(l[0]) * 9 + c(l[1]) * 3 + c(l[2])];
                let mut imax = if self.meshindex >= 0 {
                    let cached = dot3f(l, verts[g.vert_globalid[self.meshindex as usize]]);
                    let seed = dot3f(l, verts[g.vert_globalid[grid]]);
                    if seed > cached {
                        grid
                    } else {
                        self.meshindex as usize
                    }
                } else {
                    grid
                };
                let mut max = dot3f(l, verts[g.vert_globalid[imax]]);
                let mut prev = usize::MAX;
                while imax != prev {
                    prev = imax;
                    let mut i = g.vert_edgeadr[imax];
                    while g.edge_localid[i] >= 0 {
                        let sub = g.edge_localid[i] as usize;
                        let d = dot3f(l, verts[g.vert_globalid[sub]]);
                        if d > max {
                            max = d;
                            imax = sub;
                        }
                        i += 1;
                    }
                }
                self.meshindex = imax as i32;
                let global = g.vert_globalid[imax];
                self.vertindex = global as i32;
                add(mat_vec(mat, verts[global].map(f64::from)), pos)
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
                add_scl(res, dir, self.flex_radius + 0.5 * self.margin)
            }
            Kind::Prism => {
                let istart = if dir[2] < 0.0 { 0 } else { 3 };
                let mut ibest = istart;
                let mut best = dot(self.prism[istart], dir);
                for i in 1..3 {
                    let t = dot(self.prism[istart + i], dir);
                    if t > best {
                        ibest = istart + i;
                        best = t;
                    }
                }
                self.prism[ibest]
            }
        }
    }

    /// libccd's support function (`mjccd_support`), which the plane and
    /// height-field colliders still use: a mesh searched or climbed from
    /// its first vertex, the margin's half added.
    pub fn ccd_support(&mut self, dir: V3) -> V3 {
        let l = mat_t_vec(&self.mat, dir);
        let size = self.size;
        let sign = |x: f64| {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        };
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
                let t = (l[0] * l[0] + l[1] * l[1]).sqrt();
                let (x, y) = if t > MINVAL {
                    (l[0] / t * size[0], l[1] / t * size[0])
                } else {
                    (0.0, 0.0)
                };
                [x, y, sign(l[2]) * size[1]]
            }
            GeomType::Box => [0, 1, 2].map(|i| sign(l[i]) * size[i]),
            GeomType::Mesh | GeomType::Sdf => {
                let mesh = self.mesh.expect("mesh geom without mesh");
                let verts = &mesh.vert;
                let mut tmp = -1e10;
                let ibest;
                if self.kind != Kind::Hillclimb {
                    let mut b: i64 = -1;
                    for (i, v) in verts.iter().enumerate() {
                        let d = l[0] * v[0] as f64 + l[1] * v[1] as f64 + l[2] * v[2] as f64;
                        if d > tmp {
                            tmp = d;
                            b = i as i64;
                        }
                    }
                    self.meshindex = b as i32;
                    ibest = b;
                } else {
                    let g = mesh.graph.as_ref().unwrap();
                    let mut b = if self.meshindex < 0 {
                        0
                    } else {
                        self.meshindex as usize
                    };
                    let v = verts[g.vert_globalid[b]];
                    tmp = l[0] * v[0] as f64 + l[1] * v[1] as f64 + l[2] * v[2] as f64;
                    let mut change = true;
                    while change {
                        change = false;
                        let mut i = g.vert_edgeadr[b];
                        while g.edge_localid[i] >= 0 {
                            let loc = g.edge_localid[i] as usize;
                            let v = verts[g.vert_globalid[loc]];
                            let d = l[0] * v[0] as f64 + l[1] * v[1] as f64 + l[2] * v[2] as f64;
                            if d > tmp {
                                tmp = d;
                                b = loc;
                                change = true;
                            }
                            i += 1;
                        }
                    }
                    self.meshindex = b as i32;
                    ibest = g.vert_globalid[b] as i64;
                }
                if ibest < 0 {
                    [0.0; 3]
                } else {
                    verts[ibest as usize].map(f64::from)
                }
            }
            GeomType::HField => return self.support(dir),
            GeomType::Plane => [0.0; 3],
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

/// What the collider found (`mjCCDStatus`).
pub struct Status {
    pub dist: f64,
    pub separated: bool,
    pub x1: [V3; MAXCONPAIR],
    pub x2: [V3; MAXCONPAIR],
    pub nx: usize,
    max_iterations: usize,
    tolerance: f64,
    max_contacts: usize,
    dist_cutoff: f64,
    gjk_iterations: usize,
    simplex: [Vertex; 4],
    nsimplex: usize,
}

/// How hard the collider looks (`mjCCDConfig`).
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub max_iterations: usize,
    pub tolerance: f64,
    pub max_contacts: usize,
    pub dist_cutoff: f64,
}

fn discrete_geoms(o1: &Obj, o2: &Obj) -> bool {
    if o1.margin != 0.0 || o2.margin != 0.0 {
        return false;
    }
    let d = |t: GeomType| {
        matches!(
            t,
            GeomType::Mesh | GeomType::Sdf | GeomType::Box | GeomType::HField
        )
    };
    d(o1.ty) && d(o2.ty)
}

fn support(o1: &mut Obj, o2: &mut Obj, dir: V3, dir_neg: V3) -> Vertex {
    let mut v1 = o1.support(dir);
    // A flex's support has its margin already.
    if o1.margin > 0.0 && o1.kind != Kind::Flex {
        let m = 0.5 * o1.margin;
        for k in 0..3 {
            v1[k] += dir[k] * m;
        }
    }
    let mut v2 = o2.support(dir_neg);
    if o2.margin > 0.0 && o2.kind != Kind::Flex {
        let m = 0.5 * o2.margin;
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
    let get_dist = st.dist_cutoff > 0.0;
    let mut backup_gjk = !get_dist;
    let mut n = 0usize;
    let mut k = 0usize;
    let kmax = st.max_iterations;
    let mut lambda = [0.0; 4];
    let cutoff2 = st.dist_cutoff * st.dist_cutoff;
    let tol2 = st.tolerance * st.tolerance;
    st.separated = false;
    let discrete = discrete_geoms(o1, o2);
    let epsilon = if discrete { 0.0 } else { 0.5 * tol2 };
    let min_norm = if discrete { MINVAL } else { st.tolerance };

    let mut x_k = sub(st.x1[0], st.x2[0]);
    let mut x_norm = norm(x_k);
    let mut x_norm_prev = 0.0;

    while k < kmax {
        if x_norm < min_norm || (x_norm_prev - x_norm).abs() < MINVAL {
            break;
        }
        st.simplex[n] = gjk_support(o1, o2, x_k, x_norm);
        let s_k = st.simplex[n].vert;
        if dot(x_k, sub(x_k, s_k)) < epsilon {
            break;
        }
        if !get_dist {
            if dot(x_k, s_k) > 0.0 {
                st.separated = true;
                st.gjk_iterations = k;
                st.nsimplex = 0;
                st.nx = 0;
                st.dist = MAX_LIMIT;
                return;
            }
        } else if st.dist_cutoff < MAX_LIMIT {
            let vs = dot(x_k, s_k);
            if vs > 0.0 && vs * vs >= cutoff2 * (x_norm * x_norm) {
                st.separated = true;
                st.gjk_iterations = k;
                st.nsimplex = 0;
                st.nx = 0;
                st.dist = MAX_LIMIT;
                return;
            }
        }
        if n == 3 && backup_gjk {
            st.gjk_iterations = k;
            let ret = gjk_intersect(st, o1, o2);
            if ret != -1 {
                st.nx = 0;
                st.separated = ret == 0;
                st.dist = if ret > 0 { 0.0 } else { MAX_LIMIT };
                return;
            }
            k = st.gjk_iterations;
            backup_gjk = false;
        }
        lambda = subdistance(n + 1, &st.simplex);
        n = 0;
        for i in 0..4 {
            if lambda[i] == 0.0 {
                continue;
            }
            st.simplex[n] = st.simplex[i];
            lambda[n] = lambda[i];
            n += 1;
        }
        if n < 1 {
            st.gjk_iterations = k;
            st.nsimplex = 0;
            st.nx = 0;
            st.dist = MAX_LIMIT;
            st.separated = true;
            return;
        }
        let s = &st.simplex;
        x_k = lincomb(&lambda, n, [s[0].vert, s[1].vert, s[2].vert, s[3].vert]);
        x_norm_prev = x_norm;
        x_norm = norm(x_k);
        if n == 4 {
            break;
        }
        k += 1;
    }

    if n > 0 {
        let s = &st.simplex;
        st.x1[0] = lincomb(&lambda, n, [s[0].vert1, s[1].vert1, s[2].vert1, s[3].vert1]);
        st.x2[0] = lincomb(&lambda, n, [s[0].vert2, s[1].vert2, s[2].vert2, s[3].vert2]);
    }
    let tmp = gjk_support(o1, o2, x_k, x_norm);
    if dot(x_k, tmp.vert) > 0.0 {
        st.separated = true;
    }
    if n == 4 && !st.separated {
        x_norm = 0.0;
    }
    st.nx = 1;
    st.gjk_iterations = k;
    st.nsimplex = n;
    st.dist = x_norm;
}

fn signed_distance(v1: &Vertex, v2: &Vertex, v3: &Vertex) -> (f64, V3) {
    let mut normal = cross(sub(v3.vert, v1.vert), sub(v2.vert, v1.vert));
    let n2 = dot(normal, normal);
    if n2 > MINVAL2 && n2 < MAXVAL2 {
        normal = scl(normal, 1.0 / n2.sqrt());
        return (dot(normal, v1.vert), normal);
    }
    (MAX_LIMIT, normal)
}

fn gjk_intersect(st: &mut Status, o1: &mut Obj, o2: &mut Obj) -> i32 {
    let mut simplex = st.simplex;
    let mut s = [0usize, 1, 2, 3];
    let mut k = st.gjk_iterations;
    let kmax = st.max_iterations;
    while k < kmax {
        let (d0, n0) = signed_distance(&simplex[s[2]], &simplex[s[1]], &simplex[s[3]]);
        let (d1, n1) = signed_distance(&simplex[s[0]], &simplex[s[2]], &simplex[s[3]]);
        let (d2, n2) = signed_distance(&simplex[s[1]], &simplex[s[0]], &simplex[s[3]]);
        let (d3, n3) = signed_distance(&simplex[s[0]], &simplex[s[1]], &simplex[s[2]]);
        let dist = [d0, d1, d2, d3];
        let normals = [n0, n1, n2, n3];
        if dist.contains(&0.0) {
            st.gjk_iterations = k;
            return -1;
        }
        let i = if dist[0] < dist[1] { 0 } else { 1 };
        let j = if dist[2] < dist[3] { 2 } else { 3 };
        let index = if dist[i] < dist[j] { i } else { j };
        if dist[index] > 0.0 {
            st.nsimplex = 4;
            for q in 0..4 {
                st.simplex[q] = simplex[s[q]];
            }
            st.gjk_iterations = k;
            return 1;
        }
        let dir = normals[index];
        simplex[s[index]] = support(o1, o2, dir, scl(dir, -1.0));
        if dot(normals[index], simplex[s[index]].vert) < 0.0 {
            st.nsimplex = 0;
            st.gjk_iterations = k;
            return 0;
        }
        let i = (index + 1) & 3;
        let j = (index + 2) & 3;
        s.swap(i, j);
        k += 1;
    }
    st.gjk_iterations = k;
    -1
}

/// The origin's projection on the plane through three points, or `None`
/// for a degenerate triangle.
fn project_origin_plane(v1: V3, v2: V3, v3: V3) -> Option<V3> {
    let diff21 = sub(v2, v1);
    let diff31 = sub(v3, v1);
    let diff32 = sub(v3, v2);
    let n = cross(diff32, diff21);
    let nv = dot(n, v2);
    let nn = dot(n, n);
    if nn == 0.0 {
        return None;
    }
    if nv != 0.0 && nn > MINVAL {
        return Some(scl(n, nv / nn));
    }
    let n = cross(diff21, diff31);
    let nv = dot(n, v1);
    let nn = dot(n, n);
    if nn == 0.0 {
        return None;
    }
    if nv != 0.0 && nn > MINVAL {
        return Some(scl(n, nv / nn));
    }
    let n = cross(diff31, diff32);
    let nv = dot(n, v3);
    let nn = dot(n, n);
    Some(scl(n, nv / nn))
}

fn project_origin_line(v1: V3, v2: V3) -> V3 {
    let diff = sub(v2, v1);
    let s = -(dot(v2, diff) / dot(diff, diff));
    [
        v2[0] + s * diff[0],
        v2[1] + s * diff[1],
        v2[2] + s * diff[2],
    ]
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

fn subdistance(n: usize, simplex: &[Vertex; 4]) -> [f64; 4] {
    let mut lambda = [0.0; 4];
    let (s1, s2, s3, s4) = (
        simplex[0].vert,
        simplex[1].vert,
        simplex[2].vert,
        simplex[3].vert,
    );
    match n {
        4 => lambda = s3d(s1, s2, s3, s4),
        3 => {
            let l = s2d(s1, s2, s3);
            lambda[..3].copy_from_slice(&l);
        }
        2 => {
            let l = s1d(s1, s2);
            lambda[..2].copy_from_slice(&l);
        }
        _ => lambda[0] = 1.0,
    }
    lambda
}

fn s3d(s1: V3, s2: V3, s3: V3, s4: V3) -> [f64; 4] {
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
        return [c41 / m_det, c42 / m_det, c43 / m_det, c44 / m_det];
    }
    let mut lambda = [0.0; 4];
    let mut dmin = MAX_LIMIT;
    let face = |a: V3, b: V3, c: V3| {
        let l = s2d(a, b, c);
        let x = lincomb(&l, 3, [a, b, c, [0.0; 3]]);
        (l, dot(x, x))
    };
    if comp1 == 0 {
        let (l, d) = face(s2, s3, s4);
        lambda = [0.0, l[0], l[1], l[2]];
        dmin = d;
    }
    if comp2 == 0 {
        let (l, d) = face(s1, s3, s4);
        if d < dmin {
            lambda = [l[0], 0.0, l[1], l[2]];
            dmin = d;
        }
    }
    if comp3 == 0 {
        let (l, d) = face(s1, s2, s4);
        if d < dmin {
            lambda = [l[0], l[1], 0.0, l[2]];
            dmin = d;
        }
    }
    if comp4 == 0 {
        let (l, d) = face(s1, s2, s3);
        if d < dmin {
            lambda = [l[0], l[1], l[2], 0.0];
        }
    }
    lambda
}

fn s2d(s1: V3, s2: V3, s3: V3) -> [f64; 3] {
    let Some(p_o) = project_origin_plane(s1, s2, s3) else {
        let l = s1d(s1, s2);
        return [l[0], l[1], 0.0];
    };
    let m14 = s2[1] * s3[2] - s2[2] * s3[1] - s1[1] * s3[2] + s1[2] * s3[1] + s1[1] * s2[2]
        - s1[2] * s2[1];
    let m24 = s2[0] * s3[2] - s2[2] * s3[0] - s1[0] * s3[2] + s1[2] * s3[0] + s1[0] * s2[2]
        - s1[2] * s2[0];
    let m34 = s2[0] * s3[1] - s2[1] * s3[0] - s1[0] * s3[1] + s1[1] * s3[0] + s1[0] * s2[1]
        - s1[1] * s2[0];
    let (mu1, mu2, mu3) = (m14.abs(), m24.abs(), m34.abs());
    let (m_max, x, y) = if mu1 >= mu2 && mu1 >= mu3 {
        (m14, 1, 2)
    } else if mu2 >= mu3 {
        (m24, 0, 2)
    } else {
        (m34, 0, 1)
    };
    let (a, b, c, p) = (
        [s1[x], s1[y]],
        [s2[x], s2[y]],
        [s3[x], s3[y]],
        [p_o[x], p_o[y]],
    );
    let c31 = p[0] * b[1] + p[1] * c[0] + b[0] * c[1] - p[0] * c[1] - p[1] * b[0] - c[0] * b[1];
    let c32 = p[0] * c[1] + p[1] * a[0] + c[0] * a[1] - p[0] * a[1] - p[1] * c[0] - a[0] * c[1];
    let c33 = p[0] * a[1] + p[1] * b[0] + a[0] * b[1] - p[0] * b[1] - p[1] * a[0] - b[0] * a[1];
    let comp1 = same_sign2(m_max, c31);
    let comp2 = same_sign2(m_max, c32);
    let comp3 = same_sign2(m_max, c33);
    if comp1 != 0 && comp2 != 0 && comp3 != 0 {
        return [c31 / m_max, c32 / m_max, c33 / m_max];
    }
    let mut lambda = [0.0; 3];
    let mut dmin = MAX_LIMIT;
    let edge = |a: V3, b: V3| {
        let l = s1d(a, b);
        let x = lincomb(&l, 2, [a, b, [0.0; 3], [0.0; 3]]);
        (l, dot(x, x))
    };
    if comp1 == 0 {
        let (l, d) = edge(s2, s3);
        lambda = [0.0, l[0], l[1]];
        dmin = d;
    }
    if comp2 == 0 {
        let (l, d) = edge(s1, s3);
        if d < dmin {
            lambda = [l[0], 0.0, l[1]];
            dmin = d;
        }
    }
    if comp3 == 0 {
        let (l, d) = edge(s1, s2);
        if d < dmin {
            lambda = [l[0], l[1], 0.0];
        }
    }
    lambda
}

fn s1d(s1: V3, s2: V3) -> [f64; 2] {
    let p_o = project_origin_line(s1, s2);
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
    let same = same_sign2(mu_max, c1) != 0 && same_sign2(mu_max, c2) != 0;
    [
        if same { c1 / mu_max } else { 0.0 },
        if same { c2 / mu_max } else { 1.0 },
    ]
}

// ------------------------------------ EPA ------------------------------------

#[derive(Debug, Clone, Copy)]
struct Face {
    verts: [usize; 3],
    adj: [usize; 3],
    v: V3,
    dist2: f64,
    /// Index in the map; -1 not in it, -2 deleted.
    index: i32,
}

struct Polytope {
    verts: Vec<Vertex>,
    faces: Vec<Face>,
    maxfaces: usize,
    center: V3,
    map: Vec<usize>,
    h_indices: Vec<usize>,
    h_edges: Vec<usize>,
    h_w: V3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EpaStatus {
    Success,
    P2NonConvex,
    P3BadNormal,
    P3InvalidV4,
    P3InvalidV5,
    P3MissingOrigin,
    P3OriginOnFace,
    P4MissingOrigin,
}

fn insert_vertex(pt: &mut Polytope, v: &Vertex) -> usize {
    pt.verts.push(*v);
    pt.verts.len() - 1
}

fn epa_support(pt: &mut Polytope, o1: &mut Obj, o2: &mut Obj, d: V3, dnorm: f64) -> usize {
    let (mut dir, mut dir_neg) = ([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
    if dnorm > MINVAL {
        dir = [d[0] / dnorm, d[1] / dnorm, d[2] / dnorm];
        dir_neg = scl(dir, -1.0);
    }
    let v = support(o1, o2, dir, dir_neg);
    pt.verts.push(v);
    pt.verts.len() - 1
}

fn replace_simplex3(pt: &mut Polytope, st: &mut Status, v1: usize, v2: usize, v3: usize) {
    st.nsimplex = 3;
    st.simplex[0] = pt.verts[v1];
    st.simplex[1] = pt.verts[v2];
    st.simplex[2] = pt.verts[v3];
    pt.faces.clear();
    pt.verts.clear();
    pt.map.clear();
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

fn ray_triangle(v1: V3, v2: V3, v3: V3, v4: V3, v5: V3) -> i32 {
    let d12 = sub(v2, v1);
    let d13 = sub(v3, v1);
    let d14 = sub(v4, v1);
    let d15 = sub(v5, v1);
    let vol1 = det3(d13, d14, d12);
    let vol2 = det3(d14, d15, d12);
    let vol3 = det3(d15, d13, d12);
    if vol1 >= 0.0 && vol2 >= 0.0 && vol3 >= 0.0 {
        return 1;
    }
    if vol1 <= 0.0 && vol2 <= 0.0 && vol3 <= 0.0 {
        return -1;
    }
    0
}

/// Attach a face; its squared distance to the origin, zero when it has
/// no plane.
fn attach_face(
    pt: &mut Polytope,
    v1: usize,
    v2: usize,
    v3: usize,
    adj1: usize,
    adj2: usize,
    adj3: usize,
) -> f64 {
    let mut face = Face {
        verts: [v1, v2, v3],
        adj: [adj1, adj2, adj3],
        v: [0.0; 3],
        dist2: 0.0,
        index: -1,
    };
    let Some(v) = project_origin_plane(pt.verts[v3].vert, pt.verts[v2].vert, pt.verts[v1].vert)
    else {
        pt.faces.push(face);
        return 0.0;
    };
    face.v = v;
    let outward = sub(pt.verts[v1].vert, pt.center);
    if dot(face.v, outward) < 0.0 {
        face.v = scl(face.v, -1.0);
    }
    face.dist2 = dot(face.v, face.v);
    face.index = -1;
    let d = face.dist2;
    pt.faces.push(face);
    d
}

fn populate_map(pt: &mut Polytope, n: usize) {
    pt.map.clear();
    for i in 0..n {
        pt.map.push(i);
        pt.faces[i].index = i as i32;
    }
}

fn polytope2(pt: &mut Polytope, st: &mut Status, o1: &mut Obj, o2: &mut Obj) -> EpaStatus {
    let (v1, v2) = (st.simplex[0].vert, st.simplex[1].vert);
    pt.center = scl(add(v1, v2), 0.5);
    let diff = sub(v2, v1);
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
    let r = rotmat(diff);
    let d2 = mat_vec(&r, d1);
    let d3 = mat_vec(&r, d2);
    let s0 = st.simplex[0];
    let s1 = st.simplex[1];
    let v1i = insert_vertex(pt, &s0);
    let v2i = insert_vertex(pt, &s1);
    let v3i = epa_support(pt, o1, o2, d1, norm(d1));
    let v4i = epa_support(pt, o1, o2, d2, norm(d2));
    let v5i = epa_support(pt, o1, o2, d3, norm(d3));
    let (v3, v4, v5) = (pt.verts[v3i].vert, pt.verts[v4i].vert, pt.verts[v5i].vert);
    let tries = [
        ([v1i, v3i, v4i], [1, 3, 2]),
        ([v1i, v5i, v3i], [2, 4, 0]),
        ([v1i, v4i, v5i], [0, 5, 1]),
        ([v2i, v4i, v3i], [5, 0, 4]),
        ([v2i, v3i, v5i], [3, 1, 5]),
        ([v2i, v5i, v4i], [4, 2, 3]),
    ];
    for (v, a) in tries {
        if attach_face(pt, v[0], v[1], v[2], a[0], a[1], a[2]) < MINDIST2 {
            replace_simplex3(pt, st, v[0], v[1], v[2]);
            return polytope3(pt, st, o1, o2);
        }
    }
    if ray_triangle(v1, v2, v3, v4, v5) == 0 {
        return EpaStatus::P2NonConvex;
    }
    populate_map(pt, 6);
    EpaStatus::Success
}

fn tri_affine_coord(v1: V3, v2: V3, v3: V3, p: V3) -> [f64; 3] {
    let m14 = v2[1] * v3[2] - v2[2] * v3[1] - v1[1] * v3[2] + v1[2] * v3[1] + v1[1] * v2[2]
        - v1[2] * v2[1];
    let m24 = v2[0] * v3[2] - v2[2] * v3[0] - v1[0] * v3[2] + v1[2] * v3[0] + v1[0] * v2[2]
        - v1[2] * v2[0];
    let m34 = v2[0] * v3[1] - v2[1] * v3[0] - v1[0] * v3[1] + v1[1] * v3[0] + v1[0] * v2[1]
        - v1[1] * v2[0];
    let (mu1, mu2, mu3) = (m14.abs(), m24.abs(), m34.abs());
    let (m_max, x, y) = if mu1 >= mu2 && mu1 >= mu3 {
        (m14, 1, 2)
    } else if mu2 >= mu3 {
        (m24, 0, 2)
    } else {
        (m34, 0, 1)
    };
    let c31 =
        p[x] * v2[y] + p[y] * v3[x] + v2[x] * v3[y] - p[x] * v3[y] - p[y] * v2[x] - v3[x] * v2[y];
    let c32 =
        p[x] * v3[y] + p[y] * v1[x] + v3[x] * v1[y] - p[x] * v1[y] - p[y] * v3[x] - v1[x] * v3[y];
    let c33 =
        p[x] * v1[y] + p[y] * v2[x] + v1[x] * v2[y] - p[x] * v2[y] - p[y] * v1[x] - v2[x] * v1[y];
    [c31 / m_max, c32 / m_max, c33 / m_max]
}

fn tri_point_intersect(v1: V3, v2: V3, v3: V3, p: V3) -> bool {
    let l = tri_affine_coord(v1, v2, v3, p);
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

fn polytope3(pt: &mut Polytope, st: &mut Status, o1: &mut Obj, o2: &mut Obj) -> EpaStatus {
    let (v1, v2, v3) = (st.simplex[0].vert, st.simplex[1].vert, st.simplex[2].vert);
    pt.center = scl(add(add(v1, v2), v3), 1.0 / 3.0);
    let n = cross(sub(v2, v1), sub(v3, v1));
    let n_norm = norm(n);
    if n_norm < MINVAL {
        return EpaStatus::P3BadNormal;
    }
    let n_neg = scl(n, -1.0);
    let (s0, s1, s2) = (st.simplex[0], st.simplex[1], st.simplex[2]);
    let v1i = insert_vertex(pt, &s0);
    let v2i = insert_vertex(pt, &s1);
    let v3i = insert_vertex(pt, &s2);
    let v5i = epa_support(pt, o1, o2, n_neg, n_norm);
    let v4i = epa_support(pt, o1, o2, n, n_norm);
    let (v4, v5) = (pt.verts[v4i].vert, pt.verts[v5i].vert);
    if tri_point_intersect(v1, v2, v3, v4) {
        return EpaStatus::P3InvalidV4;
    }
    if tri_point_intersect(v1, v2, v3, v5) {
        return EpaStatus::P3InvalidV5;
    }
    if st.dist > 10.0 * MINVAL && !test_tetra(v1, v2, v3, v4) && !test_tetra(v1, v2, v3, v5) {
        return EpaStatus::P3MissingOrigin;
    }
    let tries = [
        ([v4i, v1i, v2i], [1, 3, 2]),
        ([v4i, v3i, v1i], [2, 4, 0]),
        ([v4i, v2i, v3i], [0, 5, 1]),
        ([v5i, v2i, v1i], [5, 0, 4]),
        ([v5i, v1i, v3i], [3, 1, 5]),
        ([v5i, v3i, v2i], [4, 2, 3]),
    ];
    for (v, a) in tries {
        if attach_face(pt, v[0], v[1], v[2], a[0], a[1], a[2]) < MINDIST3 {
            return EpaStatus::P3OriginOnFace;
        }
    }
    populate_map(pt, 6);
    EpaStatus::Success
}

fn polytope4(pt: &mut Polytope, st: &mut Status, o1: &mut Obj, o2: &mut Obj) -> EpaStatus {
    let s = st.simplex;
    let v1 = insert_vertex(pt, &s[0]);
    let v2 = insert_vertex(pt, &s[1]);
    let v3 = insert_vertex(pt, &s[2]);
    let v4 = insert_vertex(pt, &s[3]);
    let c = add(
        add(add(pt.verts[v1].vert, pt.verts[v2].vert), pt.verts[v3].vert),
        pt.verts[v4].vert,
    );
    pt.center = scl(c, 0.25);
    let tries = [
        ([v1, v2, v3], [1, 3, 2]),
        ([v1, v4, v2], [2, 3, 0]),
        ([v1, v3, v4], [0, 3, 1]),
        ([v4, v3, v2], [2, 0, 1]),
    ];
    for (v, a) in tries {
        if attach_face(pt, v[0], v[1], v[2], a[0], a[1], a[2]) < MINDIST4 {
            replace_simplex3(pt, st, v[0], v[1], v[2]);
            return polytope3(pt, st, o1, o2);
        }
    }
    if !test_tetra(
        pt.verts[v1].vert,
        pt.verts[v2].vert,
        pt.verts[v3].vert,
        pt.verts[v4].vert,
    ) {
        return EpaStatus::P4MissingOrigin;
    }
    populate_map(pt, 4);
    EpaStatus::Success
}

fn delete_face(pt: &mut Polytope, f: usize) {
    let idx = pt.faces[f].index;
    if idx >= 0 {
        let last = pt.map.pop().unwrap();
        if (idx as usize) < pt.map.len() {
            pt.map[idx as usize] = last;
            pt.faces[last].index = idx;
        }
    }
    pt.faces[f].index = -2;
}

fn get_edge(face: &Face, vertex: usize) -> usize {
    if face.verts[0] == vertex {
        0
    } else if face.verts[1] == vertex {
        1
    } else {
        2
    }
}

fn add_edge(pt: &mut Polytope, index: usize, edge: usize) {
    pt.h_edges.push(edge);
    pt.h_indices.push(index);
}

fn horizon_rec(pt: &mut Polytope, f: usize, e: usize) -> bool {
    let face = pt.faces[f];
    if dot(face.v, pt.h_w) - face.dist2 > MINVAL {
        let verts = face.verts;
        delete_face(pt, f);
        for k in 1..3 {
            let i = (e + k) % 3;
            let adj = pt.faces[f].adj[i];
            if pt.faces[adj].index > -2 {
                let adj_edge = get_edge(&pt.faces[adj], verts[(i + 1) % 3]);
                if !horizon_rec(pt, adj, adj_edge) {
                    add_edge(pt, adj, adj_edge);
                }
            }
        }
        return true;
    }
    false
}

fn horizon(pt: &mut Polytope, f: usize) {
    delete_face(pt, f);
    let face = pt.faces[f];
    let verts = face.verts;
    let adj = face.adj[0];
    let e = get_edge(&pt.faces[adj], verts[1]);
    if !horizon_rec(pt, adj, e) {
        add_edge(pt, adj, e);
    }
    let adj = face.adj[1];
    let e = get_edge(&pt.faces[adj], verts[2]);
    if pt.faces[adj].index > -2 && !horizon_rec(pt, adj, e) {
        add_edge(pt, adj, e);
    }
    let adj = face.adj[2];
    let e = get_edge(&pt.faces[adj], verts[0]);
    if pt.faces[adj].index > -2 && !horizon_rec(pt, adj, e) {
        add_edge(pt, adj, e);
    }
}

fn epa_witness(pt: &Polytope, f: usize) -> (f64, V3, V3) {
    let face = &pt.faces[f];
    let (v1, v2, v3) = (
        &pt.verts[face.verts[0]],
        &pt.verts[face.verts[1]],
        &pt.verts[face.verts[2]],
    );
    let l = tri_affine_coord(v1.vert, v2.vert, v3.vert, face.v);
    let x1 = lincomb(&l, 3, [v1.vert1, v2.vert1, v3.vert1, [0.0; 3]]);
    let x2 = lincomb(&l, 3, [v1.vert2, v2.vert2, v3.vert2, [0.0; 3]]);
    (-face.dist2.sqrt(), x1, x2)
}

fn epa(st: &mut Status, pt: &mut Polytope, o1: &mut Obj, o2: &mut Obj) -> Option<usize> {
    let mut upper = MAX_LIMIT;
    let mut upper2 = MAX_LIMIT;
    let mut face: Option<usize> = None;
    let discrete = discrete_geoms(o1, o2);
    let tolerance = if discrete { MINEPATOL } else { st.tolerance };
    let kmax = st.max_iterations.min(1000);
    let mut k = 0;
    while k < kmax {
        let pface = face;
        let mut lower2 = MAX_LIMIT;
        for &i in &pt.map {
            if pt.faces[i].dist2 < lower2 {
                face = Some(i);
                lower2 = pt.faces[i].dist2;
            }
        }
        if lower2 > upper2 || face.is_none() {
            face = pface;
            break;
        }
        let f = face.unwrap();
        if lower2 <= 0.0 {
            break;
        }
        let lower = lower2.sqrt();
        let fv = pt.faces[f].v;
        let wi = epa_support(pt, o1, o2, fv, lower);
        let w = pt.verts[wi];
        let upper_k = dot(fv, w.vert) / lower;
        if upper_k < upper {
            upper = upper_k;
            upper2 = upper * upper;
        }
        if upper - lower < tolerance {
            if k == 0 && upper < lower - 1e-10 {
                face = None;
            }
            break;
        }
        if discrete {
            let nverts = pt.verts.len() - 1;
            if pt.verts[..nverts]
                .iter()
                .any(|v| w.index1 == v.index1 && w.index2 == v.index2)
            {
                break;
            }
        }
        pt.h_w = w.vert;
        horizon(pt, f);
        if pt.h_edges.len() < 3 {
            face = None;
            break;
        }
        let nfaces = pt.faces.len();
        let nedges = pt.h_edges.len();
        if nedges > pt.maxfaces.saturating_sub(nfaces) {
            break;
        }
        let mut failed = false;
        for i in 0..nedges {
            let cur = nfaces + i;
            let (prev, next) = if i == 0 {
                (nfaces + nedges - 1, nfaces + 1)
            } else {
                (cur - 1, nfaces + (i + 1) % nedges)
            };
            let (hi, he) = (pt.h_indices[i], pt.h_edges[i]);
            let hv = pt.faces[hi].verts;
            let (v1, v2) = (hv[he], hv[(he + 1) % 3]);
            pt.faces[hi].adj[he] = cur;
            let dist2 = attach_face(pt, wi, v2, v1, prev, hi, next);
            if dist2 == 0.0 {
                face = None;
                failed = true;
                break;
            }
            if dist2 >= lower2 && dist2 <= upper2 {
                let idx = pt.map.len();
                let last = pt.faces.len() - 1;
                pt.map.push(last);
                pt.faces[last].index = idx as i32;
            }
        }
        pt.h_edges.clear();
        pt.h_indices.clear();
        if failed || pt.map.is_empty() || face.is_none() {
            break;
        }
        k += 1;
    }
    match face {
        Some(f) => {
            let (dist, x1, x2) = epa_witness(pt, f);
            st.dist = dist;
            st.x1[0] = x1;
            st.x2[0] = x2;
            st.nx = 1;
        }
        None => {
            st.nx = 0;
            st.dist = 0.0;
        }
    }
    face
}

// --------------------------------- MultiCCD ----------------------------------

fn area4(a: V3, b: V3, c: V3, d: V3) -> f64 {
    let ad = sub(d, a);
    let db = sub(b, d);
    let bc = sub(c, b);
    let ca = sub(a, c);
    let e = cross(ad, db);
    let f = cross(bc, ca);
    0.5 * norm(add(e, f))
}

fn polygon_quad(poly: &[V3]) -> [usize; 4] {
    let n = poly.len();
    let next = |i: usize| if i == n - 1 { 0 } else { i + 1 };
    let (mut a, mut b, mut c, mut d) = (0usize, 1usize, 2usize, 3usize);
    let mut res = [a, b, c, d];
    let mut m = area4(poly[a], poly[b], poly[c], poly[d]);
    while a < n {
        loop {
            let m_next = area4(poly[a], poly[b], poly[c], poly[next(d)]);
            if m_next <= m {
                break;
            }
            m = m_next;
            d = next(d);
            res = [a, b, c, d];
            loop {
                let m_next = area4(poly[a], poly[b], poly[next(c)], poly[d]);
                if m_next <= m {
                    break;
                }
                m = m_next;
                c = next(c);
                res = [a, b, c, d];
            }
            loop {
                let m_next = area4(poly[a], poly[next(b)], poly[c], poly[d]);
                if m_next <= m {
                    break;
                }
                m = m_next;
                b = next(b);
                res = [a, b, c, d];
            }
        }
        if b == a {
            b = next(b);
            if c == b {
                c = next(c);
                if d == c {
                    d = next(d);
                }
            }
        }
        a += 1;
    }
    res
}

fn plane_normal(v1: V3, v2: V3, n: V3) -> (V3, f64) {
    let v3 = add(v1, n);
    let mut res = cross(sub(v2, v1), sub(v3, v1));
    normalize(&mut res);
    (res, dot(res, v1))
}

fn halfspace(a: V3, n: V3, p: V3) -> bool {
    dot(sub(p, a), n) > -MINVAL
}

fn plane_intersect(pn: V3, pd: f64, a: V3, b: V3) -> (f64, V3) {
    let ab = sub(b, a);
    let temp = dot(pn, ab);
    if temp == 0.0 {
        return (MAX_LIMIT, [0.0; 3]);
    }
    let t = (pd - dot(pn, a)) / temp;
    (t, [a[0] + t * ab[0], a[1] + t * ab[1], a[2] + t * ab[2]])
}

fn witness_on_face(v: V3, p: V3, n: V3, dir: V3) -> (V3, V3) {
    let g = dot(sub(v, p), n).abs();
    let w1 = [v[0] + -g * dir[0], v[1] + -g * dir[1], v[2] + -g * dir[2]];
    (w1, v)
}

fn polygon_clip(st: &mut Status, face1: &[V3], face2: &[V3], n: V3, dir: V3) {
    let nface1 = face1.len();
    if nface1 < 3 {
        return;
    }
    let mut pn = Vec::with_capacity(nface1);
    let mut pd = Vec::with_capacity(nface1);
    for i in 0..nface1 {
        let (a, b) = (face1[i], face1[(i + 1) % nface1]);
        let (nn, dd) = plane_normal(a, b, n);
        pn.push(nn);
        pd.push(dd);
    }
    let mut polygon: Vec<V3> = face2.to_vec();
    let mut clipped: Vec<V3> = Vec::new();
    for e in 0..nface1 {
        let np = polygon.len();
        for i in 0..np {
            let p = polygon[i];
            let q = if i < np - 1 {
                polygon[i + 1]
            } else {
                polygon[0]
            };
            let in1 = halfspace(face1[e], pn[e], p);
            let in2 = halfspace(face1[e], pn[e], q);
            if !in1 && !in2 {
                continue;
            }
            if in1 && in2 {
                clipped.push(q);
                continue;
            }
            let (t, x) = plane_intersect(pn[e], pd[e], p, q);
            if (0.0..=1.0).contains(&t) {
                clipped.push(x);
            }
            if in2 {
                clipped.push(q);
            }
        }
        std::mem::swap(&mut polygon, &mut clipped);
        clipped.clear();
    }
    if polygon.is_empty() {
        return;
    }
    if st.max_contacts < 5 && polygon.len() > 4 {
        st.nx = 4;
        let r = polygon_quad(&polygon);
        for i in 0..4 {
            let (w1, w2) = witness_on_face(polygon[r[i]], face1[0], n, dir);
            st.x1[i] = w1;
            st.x2[i] = w2;
        }
        return;
    }
    if face2.len() == 2 && polygon.len() > 2 {
        let (mut best1, mut best2) = (0, 1);
        let mut d = 0.0;
        for i in 0..polygon.len() {
            for j in i + 1..polygon.len() {
                let diff = sub(polygon[j], polygon[i]);
                let d2 = dot(diff, diff);
                if d2 > d {
                    d = d2;
                    best1 = i;
                    best2 = j;
                }
            }
        }
        let (w1, w2) = witness_on_face(polygon[best1], face1[0], n, dir);
        st.x1[0] = w1;
        st.x2[0] = w2;
        let (w1, w2) = witness_on_face(polygon[best2], face1[0], n, dir);
        st.x1[1] = w1;
        st.x2[1] = w2;
        st.nx = 2;
        return;
    }
    let np = polygon.len().min(MAXCONPAIR);
    for i in 0..np {
        let (w1, w2) = witness_on_face(polygon[i], face1[0], n, dir);
        st.x1[i] = w1;
        st.x2[i] = w2;
    }
    st.nx = np;
}

fn globalcoord(mat: &M3, pos: Option<V3>, l: V3) -> V3 {
    let mut r = [
        mat[0] * l[0] + mat[1] * l[1] + mat[2] * l[2],
        mat[3] * l[0] + mat[4] * l[1] + mat[5] * l[2],
        mat[6] * l[0] + mat[7] * l[1] + mat[8] * l[2],
    ];
    if let Some(p) = pos {
        r = add(r, p);
    }
    r
}

fn intersect(a: &[usize], b: &[usize]) -> Vec<usize> {
    let mut res = Vec::new();
    for &x in a {
        for &y in b {
            if x == y {
                res.push(x);
                if res.len() == 2 {
                    return res;
                }
            }
        }
    }
    res
}

fn mesh_normals(o: &Obj, dim: usize, vi: [i32; 3], res: &mut Vec<V3>, resind: &mut Vec<usize>) {
    let mesh = o.mesh.unwrap();
    let pm = |v: i32| &mesh.polymap[v as usize];
    let push = |res: &mut Vec<V3>, resind: &mut Vec<usize>, p: usize| {
        res.push(globalcoord(&o.mat, None, mesh.polynormal[p]));
        resind.push(p);
    };
    match dim {
        3 => {
            let edgeset = intersect(pm(vi[0]), pm(vi[1]));
            if edgeset.is_empty() {
                return;
            }
            let faceset = intersect(&edgeset, pm(vi[2]));
            if faceset.is_empty() {
                return;
            }
            push(res, resind, faceset[0]);
        }
        2 => {
            for p in intersect(pm(vi[0]), pm(vi[1])) {
                push(res, resind, p);
            }
        }
        1 => {
            for &p in pm(vi[0]) {
                push(res, resind, p);
            }
        }
        _ => {}
    }
}

fn mesh_edge_normals(
    o: &Obj,
    dim: usize,
    v: &[V3; 3],
    v1i: i32,
    res: &mut Vec<V3>,
    endverts: &mut Vec<V3>,
) {
    let mesh = o.mesh.unwrap();
    if dim == 2 {
        endverts.push(v[1]);
        let mut r = sub(v[1], v[0]);
        normalize(&mut r);
        res.push(r);
        return;
    }
    if dim == 1 {
        for &p in &mesh.polymap[v1i as usize] {
            let poly = &mesh.polyvert[p];
            let nvert = poly.len();
            for j in 0..nvert {
                if poly[j] == v1i as usize {
                    let k = if j == 0 { nvert - 1 } else { j - 1 };
                    let e = globalcoord(&o.mat, Some(o.pos), mesh.vert[poly[k]].map(f64::from));
                    endverts.push(e);
                    let mut r = sub(e, v[0]);
                    normalize(&mut r);
                    res.push(r);
                    break;
                }
            }
        }
    }
}

fn box_normals2(mat: &M3, n: V3, res: &mut Vec<V3>, resind: &mut Vec<usize>) -> bool {
    const NORMALS: [V3; 6] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let mut l = mat_t_vec(mat, n);
    l = scl(l, 1.0 / dot(l, l).sqrt());
    for (i, nn) in NORMALS.iter().enumerate() {
        if dot(l, *nn) > FACE_TOL {
            // MuJoCo writes the first slot.
            if res.is_empty() {
                res.push([0.0; 3]);
                resind.push(0);
            }
            res[0] = globalcoord(mat, None, *nn);
            resind[0] = i;
            res.truncate(1);
            resind.truncate(1);
            return true;
        }
    }
    false
}

fn box_normals(
    o: &Obj,
    dim: usize,
    vi: [i32; 3],
    dir: V3,
    res: &mut Vec<V3>,
    resind: &mut Vec<usize>,
) {
    let mat = &o.mat;
    let (v1, v2, v3) = (vi[0], vi[1], vi[2]);
    let b = |v: i32, m: i32| v & m != 0;
    match dim {
        3 => {
            let x = (b(v1, 1) && b(v2, 1) && b(v3, 1)) as i32
                - (!b(v1, 1) && !b(v2, 1) && !b(v3, 1)) as i32;
            let y = (b(v1, 2) && b(v2, 2) && b(v3, 2)) as i32
                - (!b(v1, 2) && !b(v2, 2) && !b(v3, 2)) as i32;
            let z = (b(v1, 4) && b(v2, 4) && b(v3, 4)) as i32
                - (!b(v1, 4) && !b(v2, 4) && !b(v3, 4)) as i32;
            res.push(globalcoord(mat, None, [x as f64, y as f64, z as f64]));
            let sgn = x + y + z;
            let mut ind = Vec::new();
            if x != 0 {
                ind.push(0);
            }
            if y != 0 {
                ind.push(2);
            }
            if z != 0 {
                ind.push(4);
            }
            if sgn == -1 && !ind.is_empty() {
                ind[0] += 1;
            }
            if ind.len() == 1 {
                resind.push(ind[0]);
                return;
            }
            resind.extend(ind.iter().copied());
            if !box_normals2(mat, dir, res, resind) {
                res.clear();
                resind.clear();
            }
        }
        2 => {
            let x = (b(v1, 1) && b(v2, 1)) as i32 - (!b(v1, 1) && !b(v2, 1)) as i32;
            let y = (b(v1, 2) && b(v2, 2)) as i32 - (!b(v1, 2) && !b(v2, 2)) as i32;
            let z = (b(v1, 4) && b(v2, 4)) as i32 - (!b(v1, 4) && !b(v2, 4)) as i32;
            // Slots as MuJoCo fills them: z always lands in the second.
            let mut slots: [Option<V3>; 2] = [None, None];
            let mut ind = Vec::new();
            let mut c = 0;
            if x != 0 {
                slots[0] = Some(globalcoord(mat, None, [x as f64, 0.0, 0.0]));
                ind.push(if x > 0 { 0 } else { 1 });
                c += 1;
            }
            if y != 0 {
                slots[c] = Some(globalcoord(mat, None, [0.0, y as f64, 0.0]));
                ind.push(if y > 0 { 2 } else { 3 });
                c += 1;
            }
            if z != 0 {
                slots[1] = Some(globalcoord(mat, None, [0.0, 0.0, z as f64]));
                ind.push(if z > 0 { 4 } else { 5 });
                c += 1;
            }
            if c == 2 {
                for s in slots {
                    res.push(s.unwrap_or([0.0; 3]));
                }
                resind.extend(ind);
                return;
            }
            if !box_normals2(mat, dir, res, resind) {
                res.clear();
                resind.clear();
            }
        }
        1 => {
            let x = if v1 & 1 != 0 { 1.0 } else { -1.0 };
            let y = if v1 & 2 != 0 { 1.0 } else { -1.0 };
            let z = if v1 & 4 != 0 { 1.0 } else { -1.0 };
            res.push(globalcoord(mat, None, [x, 0.0, 0.0]));
            res.push(globalcoord(mat, None, [0.0, y, 0.0]));
            res.push(globalcoord(mat, None, [0.0, 0.0, z]));
            resind.push(if x > 0.0 { 0 } else { 1 });
            resind.push(if y > 0.0 { 2 } else { 3 });
            resind.push(if z > 0.0 { 4 } else { 5 });
        }
        _ => {}
    }
}

fn box_edge_normals(
    o: &Obj,
    dim: usize,
    v: &[V3; 3],
    v1i: i32,
    res: &mut Vec<V3>,
    endverts: &mut Vec<V3>,
) {
    let (mat, pos, size) = (&o.mat, o.pos, o.size);
    if dim == 2 {
        endverts.push(v[1]);
        let mut r = sub(v[1], v[0]);
        normalize(&mut r);
        res.push(r);
        return;
    }
    if dim == 1 {
        let x = if v1i & 1 != 0 { size[0] } else { -size[0] };
        let y = if v1i & 2 != 0 { size[1] } else { -size[1] };
        let z = if v1i & 4 != 0 { size[2] } else { -size[2] };
        for l in [[-x, y, z], [x, -y, z], [x, y, -z]] {
            let e = globalcoord(mat, Some(pos), l);
            endverts.push(e);
            let mut r = sub(e, v[0]);
            normalize(&mut r);
            res.push(r);
        }
    }
}

fn box_face(o: &Obj, idx: usize) -> Vec<V3> {
    let (mat, pos, s) = (&o.mat, o.pos, o.size);
    let c = |a: f64, b: f64, cc: f64| globalcoord(mat, Some(pos), [a, b, cc]);
    match idx {
        0 => vec![
            c(s[0], s[1], s[2]),
            c(s[0], s[1], -s[2]),
            c(s[0], -s[1], -s[2]),
            c(s[0], -s[1], s[2]),
        ],
        1 => vec![
            c(-s[0], s[1], -s[2]),
            c(-s[0], s[1], s[2]),
            c(-s[0], -s[1], s[2]),
            c(-s[0], -s[1], -s[2]),
        ],
        2 => vec![
            c(-s[0], s[1], -s[2]),
            c(s[0], s[1], -s[2]),
            c(s[0], s[1], s[2]),
            c(-s[0], s[1], s[2]),
        ],
        3 => vec![
            c(-s[0], -s[1], s[2]),
            c(s[0], -s[1], s[2]),
            c(s[0], -s[1], -s[2]),
            c(-s[0], -s[1], -s[2]),
        ],
        4 => vec![
            c(-s[0], s[1], s[2]),
            c(s[0], s[1], s[2]),
            c(s[0], -s[1], s[2]),
            c(-s[0], -s[1], s[2]),
        ],
        5 => vec![
            c(s[0], s[1], -s[2]),
            c(-s[0], s[1], -s[2]),
            c(-s[0], -s[1], -s[2]),
            c(s[0], -s[1], -s[2]),
        ],
        _ => Vec::new(),
    }
}

fn mesh_face(o: &Obj, idx: usize) -> Vec<V3> {
    let mesh = o.mesh.unwrap();
    mesh.polyvert[idx]
        .iter()
        .rev()
        .map(|&v| globalcoord(&o.mat, Some(o.pos), mesh.vert[v].map(f64::from)))
        .collect()
}

fn aligned_faces(v: &[V3], w: &[V3]) -> Option<(usize, usize)> {
    for (i, a) in v.iter().enumerate() {
        for (j, b) in w.iter().enumerate() {
            if dot(*a, *b) < -FACE_TOL {
                return Some((i, j));
            }
        }
    }
    None
}

fn aligned_face_edge(edge: &[V3], face: &[V3]) -> Option<(usize, usize)> {
    for (i, f) in face.iter().enumerate() {
        for (j, e) in edge.iter().enumerate() {
            if dot(*e, *f).abs() < EDGE_TOL {
                return Some((j, i));
            }
        }
    }
    None
}

fn simplex_dim(vi: &mut [i32; 3], v: &mut [V3; 3]) -> usize {
    if vi[0] == vi[1] {
        if vi[0] == vi[2] {
            return 1;
        }
        vi[1] = vi[2];
        v[1] = v[2];
        return 2;
    }
    if vi[2] == vi[0] || vi[2] == vi[1] {
        2
    } else {
        3
    }
}

fn face_normals(o: &Obj, dim: usize, vi: [i32; 3], dir: V3) -> (Vec<V3>, Vec<usize>) {
    let (mut n, mut idx) = (Vec::new(), Vec::new());
    match o.ty {
        GeomType::Box => box_normals(o, dim, vi, dir, &mut n, &mut idx),
        GeomType::Mesh | GeomType::Sdf => mesh_normals(o, dim, vi, &mut n, &mut idx),
        _ => {}
    }
    (n, idx)
}

fn edge_normals(o: &Obj, dim: usize, v: &[V3; 3], v1i: i32) -> (Vec<V3>, Vec<V3>) {
    let (mut n, mut ends) = (Vec::new(), Vec::new());
    match o.ty {
        GeomType::Box => box_edge_normals(o, dim, v, v1i, &mut n, &mut ends),
        GeomType::Mesh | GeomType::Sdf => mesh_edge_normals(o, dim, v, v1i, &mut n, &mut ends),
        _ => {}
    }
    (n, ends)
}

fn face_of(o: &Obj, idx: usize) -> Vec<V3> {
    match o.ty {
        GeomType::Box => box_face(o, idx),
        GeomType::Mesh | GeomType::Sdf => mesh_face(o, idx),
        _ => Vec::new(),
    }
}

/// Recover several contacts from EPA's face (`multicontact`).
fn multicontact(pt: &Polytope, face: usize, st: &mut Status, o1: &Obj, o2: &Obj) {
    for o in [o1, o2] {
        if matches!(o.ty, GeomType::Mesh | GeomType::Sdf)
            && o.mesh.is_none_or(|m| m.polyvert.is_empty())
        {
            return;
        }
    }
    let fv = pt.faces[face].verts;
    let mut v1i = [0, 1, 2].map(|k| pt.verts[fv[k]].index1);
    let mut v2i = [0, 1, 2].map(|k| pt.verts[fv[k]].index2);
    let mut v1 = [0, 1, 2].map(|k| pt.verts[fv[k]].vert1);
    let mut v2 = [0, 1, 2].map(|k| pt.verts[fv[k]].vert2);
    let mut nface1 = simplex_dim(&mut v1i, &mut v1);
    let mut nface2 = simplex_dim(&mut v2i, &mut v2);
    let dir = sub(st.x2[0], st.x1[0]);
    let dir_neg = sub(st.x1[0], st.x2[0]);
    let (mut n1, idx1) = face_normals(o1, nface1, v1i, dir_neg);
    let (mut n2, idx2) = face_normals(o2, nface2, v2i, dir);

    let mut edgecon1 = false;
    let mut edgecon2 = false;
    let mut endverts = Vec::new();
    let (i, j) = match aligned_faces(&n1, &n2) {
        Some(r) => r,
        None => {
            if nface1 < 3 && nface1 <= nface2 {
                let (n, e) = edge_normals(o1, nface1, &v1, v1i[0]);
                n1 = n;
                endverts = e;
                let Some(r) = aligned_face_edge(&n1, &n2) else {
                    return;
                };
                edgecon1 = true;
                r
            } else if nface2 < 3 {
                let (n, e) = edge_normals(o2, nface2, &v2, v2i[0]);
                n2 = n;
                endverts = e;
                let Some(r) = aligned_face_edge(&n2, &n1) else {
                    return;
                };
                edgecon2 = true;
                r
            } else {
                return;
            }
        }
    };

    let face1: Vec<V3> = if edgecon1 {
        nface1 = 2;
        vec![v1[0], endverts[i]]
    } else {
        let ind = if edgecon2 { idx1[j] } else { idx1[i] };
        face_of(o1, ind)
    };
    let face2: Vec<V3> = if edgecon2 {
        nface2 = 2;
        vec![v2[0], endverts[i]]
    } else {
        face_of(o2, idx2[j])
    };
    let _ = (nface1, nface2);

    if edgecon1 {
        let wit = scl(n2[j], -1.0);
        polygon_clip(st, &face2, &face1, n2[j], wit);
        for k in 0..st.nx {
            std::mem::swap(&mut st.x1[k], &mut st.x2[k]);
        }
        return;
    }
    if edgecon2 {
        let wit = scl(n1[j], -1.0);
        polygon_clip(st, &face1, &face2, n1[j], wit);
        return;
    }
    polygon_clip(st, &face1, &face2, n1[i], n2[j]);
}

fn inflate(st: &mut Status, margin1: f64, margin2: f64) {
    let mut n = sub(st.x2[0], st.x1[0]);
    normalize(&mut n);
    if margin1 != 0.0 {
        for k in 0..3 {
            st.x1[0][k] += margin1 * n[k];
        }
    }
    if margin2 != 0.0 {
        for k in 0..3 {
            st.x2[0][k] -= margin2 * n[k];
        }
    }
    st.dist -= margin1 + margin2;
}

/// A sphere to its centre, a capsule to its segment, for GJK's first
/// look; the radius and half the margin they leave out.
fn shrink(o: &mut Obj) -> f64 {
    let kind = match o.ty {
        GeomType::Sphere => Kind::Point,
        GeomType::Capsule => Kind::Line,
        _ => return 0.0,
    };
    let full = o.size[0] + 0.5 * o.margin;
    o.kind = kind;
    o.margin = 0.0;
    full
}

/// General convex collision (`mjc_ccd`): the signed distance, witness
/// points in the status.
pub fn ccd(cfg: &Config, st: &mut Status, o1: &mut Obj, o2: &mut Obj) -> f64 {
    st.x1[0] = o1.center();
    st.x2[0] = o2.center();
    st.gjk_iterations = 0;
    st.tolerance = cfg.tolerance;
    st.max_iterations = cfg.max_iterations;
    st.max_contacts = cfg.max_contacts;
    st.dist_cutoff = cfg.dist_cutoff;

    let rounded = |t: GeomType| matches!(t, GeomType::Sphere | GeomType::Capsule);
    if rounded(o1.ty) || rounded(o2.ty) {
        let (k1, k2) = (o1.kind, o2.kind);
        let (margin1, margin2) = (o1.margin, o2.margin);
        let full1 = shrink(o1);
        let full2 = shrink(o2);
        st.dist_cutoff += full1 + full2;
        gjk(st, o1, o2);
        st.dist_cutoff = cfg.dist_cutoff;
        o1.margin = margin1;
        o2.margin = margin2;
        o1.kind = k1;
        o2.kind = k2;
        if st.dist > st.tolerance {
            inflate(st, full1, full2);
            if st.dist > st.dist_cutoff {
                st.dist = MAX_LIMIT;
            }
            return st.dist;
        }
        if cfg.max_contacts == 0 {
            st.nx = 0;
            st.dist = 0.0;
            return 0.0;
        }
        st.gjk_iterations = 0;
        st.x1[0] = o1.center();
        st.x2[0] = o2.center();
    }
    gjk(st, o1, o2);
    if cfg.max_contacts == 0 {
        return st.dist;
    }
    if st.dist <= cfg.tolerance && st.nsimplex > 1 && !st.separated {
        st.dist = 0.0;
        let n = cfg.max_iterations;
        let mut pt = Polytope {
            verts: Vec::with_capacity(5 + n),
            faces: Vec::with_capacity(6 * n),
            maxfaces: 6 * n,
            center: [0.0; 3],
            map: Vec::with_capacity(6 * n),
            h_indices: Vec::new(),
            h_edges: Vec::new(),
            h_w: [0.0; 3],
        };
        let ret = match st.nsimplex {
            2 => polytope2(&mut pt, st, o1, o2),
            3 => polytope3(&mut pt, st, o1, o2),
            _ => polytope4(&mut pt, st, o1, o2),
        };
        if ret == EpaStatus::Success
            && let Some(face) = epa(st, &mut pt, o1, o2)
            && cfg.max_contacts > 1
        {
            multicontact(&pt, face, st, o1, o2);
        }
    }
    st.dist
}

impl Status {
    pub fn new() -> Self {
        Self {
            dist: 0.0,
            separated: false,
            x1: [[0.0; 3]; MAXCONPAIR],
            x2: [[0.0; 3]; MAXCONPAIR],
            nx: 0,
            max_iterations: 0,
            tolerance: 0.0,
            max_contacts: 0,
            dist_cutoff: 0.0,
            gjk_iterations: 0,
            simplex: [Vertex::default(); 4],
            nsimplex: 0,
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
/// pair's margin added back.
pub fn penetration(
    tolerance: f64,
    iterations: usize,
    o1: &mut Obj,
    o2: &mut Obj,
    ncon: usize,
    margin: f64,
) -> Vec<Found> {
    let cfg = Config {
        max_iterations: iterations,
        tolerance,
        max_contacts: ncon,
        dist_cutoff: 0.0,
    };
    let mut st = Status::new();
    let dist = ccd(&cfg, &mut st, o1, o2);
    let mut out = Vec::new();
    if dist < 0.0 {
        for i in 0..st.nx {
            let mut normal = sub(st.x1[i], st.x2[i]);
            normalize(&mut normal);
            out.push(Found {
                dist: margin + dist,
                pos: [
                    0.5 * (st.x1[i][0] + st.x2[i][0]),
                    0.5 * (st.x1[i][1] + st.x2[i][1]),
                    0.5 * (st.x1[i][2] + st.x2[i][2]),
                ],
                normal,
            });
        }
    }
    out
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
        let c = penetration(1e-6, 35, &mut a, &mut b, 1, 0.0);
        assert_eq!(c.len(), 1);
        assert!((c[0].dist + 0.2).abs() < 1e-9, "{:?}", c[0]);
        assert!((c[0].normal[0] - 1.0).abs() < 1e-9);
    }

    /// A box resting on a cylinder's flat end: one contact by default; a
    /// face-face pair of boxes, clipped, gives four.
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
        let c = penetration(1e-6, 35, &mut a, &mut b, 4, 0.0);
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
        assert!(penetration(1e-6, 35, &mut a, &mut b, 1, 0.0).is_empty());
        let (d, _, _) = distance(1e-6, 35, &mut a, &mut b, 10.0);
        assert!((d - 0.3).abs() < 1e-5, "{d}");
    }
}
