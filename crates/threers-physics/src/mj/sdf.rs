//! Signed-distance collisions (`engine_collision_sdf.c`): an `sdf` geom
//! answers "how far, and which way" anywhere around it — from its octree,
//! or a primitive's closed form — and contacts are found by descending
//! that field from many starting points: Frank–Wolfe over each nearby
//! triangle of a mesh, gradient descent of a combined field between two
//! distance fields.

use super::math::*;
use super::model::*;
use super::sdf_build::Octree;
use super::Data;

/// `mjMAXVAL`.
const MAXVAL: f64 = 1e10;
/// Contacts kept per pair (`mjMAXCONPAIR`).
const MAXCONPAIR: usize = 50;

/// A contact found: depth, point and normal (into the distance field's geom).
#[derive(Debug, Clone, Copy)]
pub struct SdfContact {
    pub dist: f64,
    pub pos: V3,
    pub normal: V3,
}

fn octree(m: &Model, g: usize) -> &Octree {
    m.geoms[g]
        .mesh
        .as_ref()
        .and_then(|mesh| mesh.octree.as_ref())
        .expect("an sdf geom's mesh has its octree")
}

/// `mju_max`, `mju_min`, `mju_clip`, `mju_isBad`: comparisons as MuJoCo writes them.
fn mx(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn mn(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn clip(x: f64, lo: f64, hi: f64) -> f64 {
    mx(lo, mn(hi, x))
}

fn is_bad(x: f64) -> bool {
    x.is_nan() || x > MAXVAL || x < -MAXVAL
}

/// `isValidVec3`.
fn valid3(v: V3) -> bool {
    !is_bad(v[0]) && !is_bad(v[1]) && !is_bad(v[2])
}

/// `boxProjection`: the distance outside `box`, `point` pulled just inside
/// (and clamped to the box); inside, the (negative) depth.
fn box_projection(point: &mut V3, b: &[f64; 6]) -> f64 {
    let r = [point[0] - b[0], point[1] - b[1], point[2] - b[2]];
    let q = [r[0].abs() - b[3], r[1].abs() - b[4], r[2].abs() - b[5]];
    let eps = 1e-6;
    if q[0] <= 0.0 && q[1] <= 0.0 && q[2] <= 0.0 {
        return mx(q[0], mx(q[1], q[2]));
    }
    let mut dist_sqr = 0.0;
    for k in 0..3 {
        if q[k] >= 0.0 {
            dist_sqr += q[k] * q[k];
            point[k] -= if r[k] > 0.0 {
                q[k] + eps
            } else {
                -(q[k] + eps)
            };
            point[k] = clip(point[k], b[k] - b[k + 3], b[k] + b[k + 3]);
        }
    }
    dist_sqr.sqrt()
}

/// `findOctLeafFrom`: the leaf holding `p`, descending from the subtree
/// `start_node` when `p` is strictly inside it, else from the root.
fn find_oct_leaf_from(o: &Octree, start_node: usize, p: V3) -> usize {
    let eps = 1e-8;
    let mut node = start_node;
    if node > 0 {
        let b = &o.aabb[node];
        if (0..3).any(|k| p[k] <= b[k] - b[k + 3] + eps || p[k] >= b[k] + b[k + 3] - eps) {
            node = 0;
        }
    }
    if node == 0 {
        let b = &o.aabb[0];
        if (0..3).any(|k| p[k] + eps < b[k] - b[k + 3] || p[k] - eps > b[k] + b[k + 3]) {
            panic!("octree node not found");
        }
    }
    for _ in 0..100 {
        let ch = &o.child[node];
        if ch[0] < 0 {
            return node;
        }
        let c = &o.aabb[node];
        let idx = (p[0] >= c[0]) as usize
            | ((p[1] >= c[1]) as usize) << 1
            | ((p[2] >= c[2]) as usize) << 2;
        node = ch[idx] as usize;
    }
    panic!("octree node not found");
}

/// `oct_distGradFrom`: the octree's signed distance at `p` and, when asked
/// and the distance is within `max_dist`, its gradient — the trilinear
/// cell's inside the octree, forward differences outside.
fn oct_dist_grad_from(
    o: &Octree,
    grad: Option<&mut V3>,
    p: V3,
    max_dist: f64,
    start_node: usize,
) -> f64 {
    let mut point = p;
    let box_dist = box_projection(&mut point, &o.aabb[0]);
    let node = find_oct_leaf_from(o, if box_dist > 0.0 { 0 } else { start_node }, point);
    let b = &o.aabb[node];
    let cf = &o.coeff[node];
    let inv_cell = [0.5 / b[3], 0.5 / b[4], 0.5 / b[5]];
    let u0 = (point[0] - (b[0] - b[3])) * inv_cell[0];
    let u1 = (point[1] - (b[1] - b[4])) * inv_cell[1];
    let u2 = (point[2] - (b[2] - b[5])) * inv_cell[2];
    let (v0, v1, v2) = (1.0 - u0, 1.0 - u1, 1.0 - u2);
    let c00 = cf[0] * v0 + cf[1] * u0;
    let c10 = cf[2] * v0 + cf[3] * u0;
    let c01 = cf[4] * v0 + cf[5] * u0;
    let c11 = cf[6] * v0 + cf[7] * u0;
    let c0 = c00 * v1 + c10 * u1;
    let c1 = c01 * v1 + c11 * u1;
    let sdf = c0 * v2 + c1 * u2;
    let dist = if box_dist > 0.0 { sdf + box_dist } else { sdf };
    if let Some(grad) = grad {
        if dist > max_dist {
            *grad = [0.0; 3];
        } else if box_dist <= 0.0 {
            let (dx00, dx10) = (cf[1] - cf[0], cf[3] - cf[2]);
            let (dx01, dx11) = (cf[5] - cf[4], cf[7] - cf[6]);
            grad[0] = ((dx00 * v1 + dx10 * u1) * v2 + (dx01 * v1 + dx11 * u1) * u2) * inv_cell[0];
            grad[1] = ((c10 - c00) * v2 + (c11 - c01) * u2) * inv_cell[1];
            grad[2] = (c1 - c0) * inv_cell[2];
        } else {
            let eps = 1e-8;
            let px = [p[0] + eps, p[1], p[2]];
            let py = [p[0], p[1] + eps, p[2]];
            let pz = [p[0], p[1], p[2] + eps];
            grad[0] = (oct_dist_grad_from(o, None, px, MAXVAL, 0) - dist) / eps;
            grad[1] = (oct_dist_grad_from(o, None, py, MAXVAL, 0) - dist) / eps;
            grad[2] = (oct_dist_grad_from(o, None, pz, MAXVAL, 0) - dist) / eps;
        }
    }
    dist
}

/// `oct_distance`.
fn oct_distance(o: &Octree, p: V3) -> f64 {
    oct_dist_grad_from(o, None, p, MAXVAL, 0)
}

/// `oct_gradient`.
fn oct_gradient(o: &Octree, point: V3) -> V3 {
    let mut g = [0.0; 3];
    oct_dist_grad_from(o, Some(&mut g), point, MAXVAL, 0);
    g
}

fn norm3(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn radial_field(a: V3, x: V3, size: V3) -> V3 {
    let mut f = [-size[0] / a[0], -size[1] / a[1], -size[2] / a[2]];
    normalize(&mut f);
    for k in 0..3 {
        if x[k] < 0.0 {
            f[k] = -f[k];
        }
    }
    f
}

/// A geom's signed distance at `x` in its frame, if it has a field: a
/// primitive, or a mesh with its octree.
pub fn distance(m: &Model, g: usize, x: V3) -> Option<f64> {
    let geom = &m.geoms[g];
    match geom.ty {
        GeomType::HField => None,
        GeomType::Mesh | GeomType::Sdf
            if geom.sdf_plugin.is_none()
                && geom.mesh.as_ref().is_none_or(|mm| mm.octree.is_none()) =>
        {
            None
        }
        ty => Some(geom_distance(m, g, ty, x)),
    }
}

/// `geomDistance`: one geom's signed distance at `x`, in its frame.
fn geom_distance(m: &Model, g: usize, ty: GeomType, x: V3) -> f64 {
    let size = m.geoms[g].size;
    match ty {
        GeomType::Plane => x[2],
        GeomType::Sphere => norm3(x) - size[0],
        GeomType::Box => {
            let a = [
                x[0].abs() - size[0],
                x[1].abs() - size[1],
                x[2].abs() - size[2],
            ];
            if a[0] >= 0.0 || a[1] >= 0.0 || a[2] >= 0.0 {
                let b = [a[0].max(0.0), a[1].max(0.0), a[2].max(0.0)];
                return norm3(b) + a[0].max(a[1].max(a[2])).min(0.0);
            }
            let b = radial_field(a, x, size);
            let t = [-a[0] / b[0].abs(), -a[1] / b[1].abs(), -a[2] / b[2].abs()];
            -t[0].min(t[1].min(t[2])) * norm3(b)
        }
        GeomType::Capsule => {
            let a = [x[0], x[1], x[2] - x[2].clamp(-size[1], size[1])];
            norm3(a) - size[0]
        }
        GeomType::Ellipsoid => {
            let a = [x[0] / size[0], x[1] / size[1], x[2] / size[2]];
            let b = [a[0] / size[0], a[1] / size[1], a[2] / size[2]];
            let k0 = norm3(a);
            let k1 = norm3(b);
            if k1 < MINVAL {
                return -mn(size[0], mn(size[1], size[2]));
            }
            k0 * (k0 - 1.0) / k1
        }
        GeomType::Cylinder => {
            let a = [
                (x[0] * x[0] + x[1] * x[1]).sqrt() - size[0],
                x[2].abs() - size[1],
            ];
            let b = [a[0].max(0.0), a[1].max(0.0)];
            a[0].max(a[1]).min(0.0) + (b[0] * b[0] + b[1] * b[1]).sqrt()
        }
        GeomType::Sdf if m.geoms[g].sdf_plugin.is_some() => {
            m.geoms[g].sdf_plugin.as_ref().unwrap().distance(x)
        }
        GeomType::Sdf | GeomType::Mesh => oct_distance(octree(m, g), x),
        GeomType::HField => 0.0,
    }
}

/// The field's gradient at `x` in the geom's frame (`mjc_gradient`).
pub fn gradient(m: &Model, g: usize, x: V3) -> V3 {
    geom_gradient(m, g, m.geoms[g].ty, x)
}

/// `geomGradient`.
fn geom_gradient(m: &Model, g: usize, ty: GeomType, x: V3) -> V3 {
    let size = m.geoms[g].size;
    match ty {
        GeomType::Plane => [0.0, 0.0, 1.0],
        GeomType::Sphere => {
            let c = mx(norm3(x), 1.0 / MAXVAL);
            [x[0] * (1.0 / c), x[1] * (1.0 / c), x[2] * (1.0 / c)]
        }
        GeomType::Box => {
            let a = [
                x[0].abs() - size[0],
                x[1].abs() - size[1],
                x[2].abs() - size[2],
            ];
            let k = if a[0] > a[1] { 0 } else { 1 };
            let l = if a[2] > a[k] { 2 } else { k };
            if a[l] < 0.0 {
                radial_field(a, x, size)
            } else {
                let b = [a[0].max(0.0), a[1].max(0.0), a[2].max(0.0)];
                let c = norm3(b);
                let mut g = [0.0; 3];
                if c == 0.0 {
                    // On the surface: the faces it lies on, summed.
                    for j in 0..3 {
                        if a[j] == 0.0 {
                            g[j] = if x[j] < 0.0 { -1.0 } else { 1.0 };
                        }
                    }
                    normalize(&mut g);
                } else {
                    for i in 0..3 {
                        g[i] = if a[i] > 0.0 {
                            b[i] / c * x[i] / x[i].abs()
                        } else {
                            0.0
                        };
                    }
                }
                g
            }
        }
        GeomType::Capsule => {
            let a = [x[0], x[1], x[2] - x[2].clamp(-size[1], size[1])];
            let c = mx(norm3(a), 1.0 / MAXVAL);
            [a[0] / c, a[1] / c, a[2] / c]
        }
        GeomType::Ellipsoid => {
            let a = [x[0] / size[0], x[1] / size[1], x[2] / size[2]];
            let b = [a[0] / size[0], a[1] / size[1], a[2] / size[2]];
            let k0 = norm3(a);
            let k1 = norm3(b);
            if k0 < MINVAL || k1 < MINVAL {
                return [0.0; 3];
            }
            let ik0 = 1.0 / k0;
            let ik1 = 1.0 / k1;
            let gk0 = [b[0] * ik0, b[1] * ik0, b[2] * ik0];
            let gk1 = [
                b[0] * ik1 / (size[0] * size[0]),
                b[1] * ik1 / (size[1] * size[1]),
                b[2] * ik1 / (size[2] * size[2]),
            ];
            let df0 = (2.0 * k0 - 1.0) * ik1;
            let df1 = k0 * (k0 - 1.0) * ik1 * ik1;
            let mut g = [
                gk0[0] * df0 - gk1[0] * df1,
                gk0[1] * df0 - gk1[1] * df1,
                gk0[2] * df0 - gk1[2] * df1,
            ];
            if norm3(g) < MINVAL {
                return [0.0; 3];
            }
            normalize(&mut g);
            g
        }
        GeomType::Cylinder => {
            let c = (x[0] * x[0] + x[1] * x[1]).sqrt();
            let e = x[2].abs();
            let a = [c - size[0], e - size[1]];
            let lim = 1.0 / MAXVAL;
            let ga = [x[0] / c.max(lim), x[1] / c.max(lim), x[2] / e.max(lim)];
            let j = if a[0] > a[1] { 0 } else { 1 };
            if a[j] <= 0.0 {
                [
                    if j == 0 { ga[0] } else { 0.0 },
                    if j == 0 { ga[1] } else { 0.0 },
                    if j == 1 { ga[2] } else { 0.0 },
                ]
            } else {
                let b = [a[0].max(0.0), a[1].max(0.0)];
                let bn = (b[0] * b[0] + b[1] * b[1]).sqrt().max(lim);
                [ga[0] * b[0] / bn, ga[1] * b[0] / bn, ga[2] * b[1] / bn]
            }
        }
        GeomType::Sdf if m.geoms[g].sdf_plugin.is_some() => {
            m.geoms[g].sdf_plugin.as_ref().unwrap().gradient(x)
        }
        GeomType::Sdf | GeomType::Mesh => oct_gradient(octree(m, g), x),
        GeomType::HField => [0.0; 3],
    }
}

/// A geom's box in its own frame, `[center, half-size]` (`geom_aabb`).
pub fn geom_aabb(m: &Model, g: usize) -> [f64; 6] {
    let geom = &m.geoms[g];
    if let Some(a) = geom.aabb {
        return a;
    }
    let s = geom.size;
    let aamm = match geom.ty {
        GeomType::Sphere => [-s[0], -s[0], -s[0], s[0], s[0], s[0]],
        GeomType::Capsule => [-s[0], -s[0], -(s[0] + s[1]), s[0], s[0], s[0] + s[1]],
        GeomType::Cylinder => [-s[0], -s[0], -s[1], s[0], s[0], s[1]],
        GeomType::Mesh | GeomType::Sdf => geom.mesh.as_ref().map_or([0.0; 6], |mm| mm.aamm),
        GeomType::Plane => [-MAXVAL, -MAXVAL, -MAXVAL, MAXVAL, MAXVAL, 0.0],
        GeomType::HField => geom.hfield.as_ref().map_or([0.0; 6], |h| {
            let hs = h.sizes();
            [-hs[0], -hs[1], -hs[3], hs[0], hs[1], hs[2]]
        }),
        _ => [-s[0], -s[1], -s[2], s[0], s[1], s[2]],
    };
    [
        (aamm[3] + aamm[0]) / 2.0,
        (aamm[4] + aamm[1]) / 2.0,
        (aamm[5] + aamm[2]) / 2.0,
        (aamm[3] - aamm[0]) / 2.0,
        (aamm[4] - aamm[1]) / 2.0,
        (aamm[5] - aamm[2]) / 2.0,
    ]
}

// ---------------------------------------------------------------------
// The unified narrowphase (`collideSdfPair`): each geom's surface is
// seeded with points — a mesh's triangles, a primitive's fixed pattern,
// an octree's zero crossings, a plugin's marching-cubes mesh — each seed
// is measured against the other geom's field, the deepest are slid along
// their own surface toward the other (the polish), and what is left is
// thinned by farthest-point sampling.

/// `kMaxSdfSeeds`, `kMaxSdfPolish`, `kMaxSdfCand`, `kMaxTreeStack`,
/// `kOctStopDepth`, `kPolishImproveEps`.
const MAX_SDF_SEEDS: usize = 512;
const MAX_SDF_POLISH: usize = 3;
const MAX_SDF_CAND: usize = 64;
const MAX_TREE_STACK: usize = 256;
const OCT_STOP_DEPTH: usize = 4;
const POLISH_IMPROVE_EPS: f64 = 1e-9;

/// `contactTol`: the distance under which two contacts are one, as the
/// convex colliders filter theirs.
fn contact_tol(r1: f64, r2: f64) -> f64 {
    let r = if r1 > 0.0 && r2 > 0.0 {
        mn(r1, r2)
    } else {
        mx(r1, r2)
    };
    mx(MINVAL, 1e-3 * r)
}

/// `SdfGeom`: one geom of the pair.
struct SdfGeom<'a> {
    g: usize,
    ty: GeomType,
    /// An `sdf` geom whose field is a plugin's function.
    plugin: bool,
    mesh: Option<&'a super::mesh::MeshData>,
    pos: V3,
    mat: &'a M3,
    aabb: [f64; 6],
    rbound: f64,
}

/// `SdfSeed`: a candidate contact and the point of the source surface it
/// came from.
#[derive(Clone, Copy)]
struct SdfSeed {
    pos: V3,
    normal: V3,
    dist: f64,
    x_src: V3,
    n_src: V3,
    h_local: f64,
    /// 0: from geom 1's surface into geom 2; 1: the other way (for a
    /// flex, which face of its element the seed lies on).
    side: usize,
    /// The flex's element, when the seed is of one.
    elem: usize,
}

/// `SdfSeedBuf`: at most `cap` seeds, a shallower one refused once full.
struct SeedBuf {
    data: Vec<SdfSeed>,
    cap: usize,
    worst: usize,
    worst_dist: f64,
}

impl SeedBuf {
    fn new(cap: usize) -> Self {
        SeedBuf {
            data: Vec::new(),
            cap,
            worst: 0,
            worst_dist: -MAXVAL,
        }
    }

    /// `pushSeed`.
    fn push(&mut self, item: SdfSeed) {
        if self.data.len() < self.cap {
            let idx = self.data.len();
            self.data.push(item);
            if idx == 0 || item.dist > self.worst_dist {
                self.worst = idx;
                self.worst_dist = item.dist;
            }
            return;
        }
        if item.dist >= self.worst_dist {
            return;
        }
        self.data[self.worst] = item;
        let mut worst = 0;
        let mut wdist = self.data[0].dist;
        for i in 1..self.cap {
            if self.data[i].dist > wdist {
                worst = i;
                wdist = self.data[i].dist;
            }
        }
        self.worst = worst;
        self.worst_dist = wdist;
    }
}

/// `BoxCull`: the source's frame seen from the target's, and the target's
/// padded box in both frames.
struct BoxCull {
    rot: M3,
    trans: V3,
    smin: V3,
    smax: V3,
    dmin: V3,
    dmax: V3,
    active: bool,
}

/// `mji_mulMatTMat3`.
fn mul_mat_t_mat(a: &M3, b: &M3) -> M3 {
    [
        a[0] * b[0] + a[3] * b[3] + a[6] * b[6],
        a[0] * b[1] + a[3] * b[4] + a[6] * b[7],
        a[0] * b[2] + a[3] * b[5] + a[6] * b[8],
        a[1] * b[0] + a[4] * b[3] + a[7] * b[6],
        a[1] * b[1] + a[4] * b[4] + a[7] * b[7],
        a[1] * b[2] + a[4] * b[5] + a[7] * b[8],
        a[2] * b[0] + a[5] * b[3] + a[8] * b[6],
        a[2] * b[1] + a[5] * b[4] + a[8] * b[7],
        a[2] * b[2] + a[5] * b[5] + a[8] * b[8],
    ]
}

/// `initSdfGeom`.
fn init_sdf_geom<'a>(m: &'a Model, d: &'a Data, g: usize) -> SdfGeom<'a> {
    let geom = &m.geoms[g];
    SdfGeom {
        g,
        ty: geom.ty,
        plugin: geom.ty == GeomType::Sdf && geom.sdf_plugin.is_some(),
        mesh: match geom.ty {
            GeomType::Sdf | GeomType::Mesh => geom.mesh.as_deref(),
            _ => None,
        },
        pos: d.geom_xpos[g],
        mat: &d.geom_xmat[g],
        aabb: geom_aabb(m, g),
        rbound: geom.rbound,
    }
}

impl SdfGeom<'_> {
    /// An `sdf` geom read from its mesh's octree, whose lookup gives the
    /// gradient with the distance.
    fn free_grad(&self) -> bool {
        self.ty == GeomType::Sdf && !self.plugin
    }

    fn octree(&self) -> Option<&Octree> {
        self.mesh.and_then(|mm| mm.octree.as_ref())
    }

    /// `useMeshBvhTarget`: a mesh without an octree, answered by the
    /// closest point of its triangles.
    fn bvh_target(&self) -> bool {
        self.ty == GeomType::Mesh && self.octree().is_none()
    }

    /// `sdfGeomDist`.
    fn dist(&self, m: &Model, p: V3) -> f64 {
        geom_distance(m, self.g, self.ty, p)
    }

    /// `sdfGeomGrad`.
    fn grad(&self, m: &Model, p: V3) -> V3 {
        geom_gradient(m, self.g, self.ty, p)
    }

    /// `sdfGeomDistGradFrom`: distance and, within `max_dist`, gradient
    /// (left as it was beyond).
    fn dist_grad_from(
        &self,
        m: &Model,
        grad: &mut V3,
        p: V3,
        max_dist: f64,
        start_node: usize,
    ) -> f64 {
        if self.free_grad() {
            return oct_dist_grad_from(
                self.octree().expect("an sdf geom's mesh has its octree"),
                Some(grad),
                p,
                max_dist,
                start_node,
            );
        }
        let dist = self.dist(m, p);
        if !is_bad(dist) && dist <= max_dist {
            *grad = self.grad(m, p);
        }
        dist
    }
}

/// `initBoxCull`: from the source's frame to `dst`'s, with `dst`'s box
/// padded by `pad`.
fn init_box_cull(pos_src: V3, mat_src: &M3, dst: &SdfGeom, pad: f64) -> BoxCull {
    let dp = sub(pos_src, dst.pos);
    let mut c = BoxCull {
        rot: mul_mat_t_mat(dst.mat, mat_src),
        trans: mat_t_vec(dst.mat, dp),
        smin: [0.0; 3],
        smax: [0.0; 3],
        dmin: [0.0; 3],
        dmax: [0.0; 3],
        active: dst.ty != GeomType::Plane,
    };
    if !c.active {
        return c;
    }
    let mut cd = [0.0; 3];
    let mut hd = [0.0; 3];
    for i in 0..3 {
        c.dmin[i] = dst.aabb[i] - dst.aabb[3 + i] - pad;
        c.dmax[i] = dst.aabb[i] + dst.aabb[3 + i] + pad;
        cd[i] = dst.aabb[i] - c.trans[i];
        hd[i] = dst.aabb[3 + i] + pad;
    }
    let cs = mat_t_vec(&c.rot, cd);
    for i in 0..3 {
        let hs = c.rot[i].abs() * hd[0] + c.rot[3 + i].abs() * hd[1] + c.rot[6 + i].abs() * hd[2];
        c.smin[i] = cs[i] - hs;
        c.smax[i] = cs[i] + hs;
    }
    c
}

impl BoxCull {
    /// The source's point in the target's frame.
    fn map(&self, x: V3) -> V3 {
        add(mat_vec(&self.rot, x), self.trans)
    }

    /// `boxCullOverlaps`: whether a box of the source's frame reaches the
    /// target's padded box, tested in both frames.
    fn overlaps(&self, b: &[f64; 6]) -> bool {
        if !self.active {
            return true;
        }
        if b[0] + b[3] < self.smin[0]
            || b[0] - b[3] > self.smax[0]
            || b[1] + b[4] < self.smin[1]
            || b[1] - b[4] > self.smax[1]
            || b[2] + b[5] < self.smin[2]
            || b[2] - b[5] > self.smax[2]
        {
            return false;
        }
        let cd = self.map([b[0], b[1], b[2]]);
        for i in 0..3 {
            let hd = self.rot[3 * i].abs() * b[3]
                + self.rot[3 * i + 1].abs() * b[4]
                + self.rot[3 * i + 2].abs() * b[5];
            if cd[i] + hd < self.dmin[i] || cd[i] - hd > self.dmax[i] {
                return false;
            }
        }
        true
    }
}

/// `loadMeshTri`: a triangle's corners and unit normal; `None` for the
/// normal of a degenerate one.
fn load_mesh_tri(mesh: &super::mesh::MeshData, fid: usize) -> ([V3; 3], Option<V3>) {
    let f = mesh.faces[fid];
    let tri = f.map(|v| mesh.vert[v].map(f64::from));
    let e1 = sub(tri[1], tri[0]);
    let e2 = sub(tri[2], tri[0]);
    let mut fnrm = cross(e1, e2);
    let ok = normalize(&mut fnrm) >= MINVAL;
    (tri, ok.then_some(fnrm))
}

/// `projectToSurfaceFrom`: damped Newton steps of `x` onto the zero of
/// `sg`'s field, starting from a known value (and gradient) when given;
/// the gradient there on success.
#[allow(clippy::too_many_arguments)]
fn project_to_surface_from(
    m: &Model,
    sg: &SdfGeom,
    x: &mut V3,
    phi_in: Option<(f64, Option<V3>)>,
    r_ref: f64,
    max_step: f64,
    max_it: usize,
    tol_out: f64,
    start_node: usize,
    want_g: bool,
) -> Option<V3> {
    let free_grad = sg.free_grad();
    let tol = 1e-5 * r_ref;
    let mut phi;
    let mut g = [0.0; 3];
    let mut have_g = false;
    match phi_in {
        Some((p, g_in)) => {
            phi = p;
            if let Some(gi) = g_in {
                g = gi;
                have_g = true;
            }
        }
        None => {
            phi = if free_grad {
                oct_dist_grad_from(sg.octree().unwrap(), Some(&mut g), *x, MAXVAL, start_node)
            } else {
                sg.dist(m, *x)
            };
            if is_bad(phi) {
                return None;
            }
            have_g = free_grad;
        }
    }
    let mut it = 0;
    while it < max_it && phi.abs() > tol {
        if !have_g {
            g = sg.grad(m, *x);
        }
        if !valid3(g) {
            return None;
        }
        let g2 = dot(g, g);
        if g2 < 1e-12 {
            return None;
        }
        let s = -clip(phi / g2, -max_step, max_step);
        for k in 0..3 {
            x[k] += g[k] * s;
        }
        if free_grad {
            let more_it = it + 1 < max_it;
            let need_g = more_it || want_g;
            let grad_lim = if more_it { MAXVAL } else { tol_out };
            phi = oct_dist_grad_from(
                sg.octree().unwrap(),
                if need_g { Some(&mut g) } else { None },
                *x,
                grad_lim,
                start_node,
            );
            have_g = need_g;
        } else {
            phi = sg.dist(m, *x);
            have_g = false;
        }
        if is_bad(phi) {
            return None;
        }
        it += 1;
    }
    if phi.abs() > tol_out {
        return None;
    }
    if want_g && !have_g {
        g = sg.grad(m, *x);
    }
    Some(g)
}

/// `queryTargetDistGrad`: the target's signed distance and unit outward
/// gradient at `p_dst`, when within `max_dist`.
fn query_target_dist_grad(
    m: &Model,
    dst: &SdfGeom,
    p_dst: V3,
    max_dist: f64,
    r_ref: f64,
) -> Option<(f64, V3)> {
    if dst.bvh_target() {
        // A mesh without an octree may be an open sheet: no deeper than
        // a quarter of the reference radius behind it.
        let t_back = 0.25 * r_ref;
        let (dist, n) = mesh_closest_signed_point(dst.mesh?, p_dst, max_dist, r_ref)?;
        if is_bad(dist) || dist < -t_back {
            return None;
        }
        return Some((dist, n));
    }
    // The gradient is read only when the lookup wrote it.
    let mut g = [f64::NAN; 3];
    let dist = dst.dist_grad_from(m, &mut g, p_dst, max_dist, 0);
    if is_bad(dist) || dist > max_dist {
        return None;
    }
    if !valid3(g) || normalize(&mut g) < MINVAL {
        return None;
    }
    Some((dist, g))
}

/// `setSeedContact`: the contact — at the midpoint, its normal from geom
/// 1 to geom 2 — of a point of the target's frame at `dist` along `g_dst`.
fn set_seed_contact(
    sc: &mut SdfSeed,
    dst: &SdfGeom,
    p_dst: V3,
    g_dst: V3,
    dist: f64,
    is_side2: bool,
) {
    let (n_dst, shift) = if !is_side2 {
        (scl(g_dst, -1.0), 0.5 * dist)
    } else {
        (g_dst, -0.5 * dist)
    };
    let pos_dst = add_scl(p_dst, n_dst, shift);
    sc.pos = add(mat_vec(dst.mat, pos_dst), dst.pos);
    sc.normal = mat_vec(dst.mat, n_dst);
    sc.dist = dist;
}

/// `evalSeedAgainstTarget`: a point of the source's surface and its
/// normal, measured in the target's field; kept when within the margin
/// (and a pad when it will be polished) and the surfaces face each other.
#[allow(clippy::too_many_arguments)]
fn eval_seed_against_target(
    m: &Model,
    src: &SdfGeom,
    dst: &SdfGeom,
    cull: &BoxCull,
    x_src_in: V3,
    n_src_in: V3,
    h_local: f64,
    r_ref: f64,
    margin: f64,
    n_polish: usize,
    is_side2: bool,
    src_oct_hint: usize,
    buf: &mut SeedBuf,
) {
    let mut x_src = x_src_in;
    let mut n_src = n_src_in;
    let mut p_dst = cull.map(x_src);
    let pad_cand = if n_polish > 0 {
        mn(0.15 * h_local, 0.015 * r_ref)
    } else {
        0.0
    };
    let qm = margin + pad_cand;
    if cull.active {
        let pad = mx(0.0, qm);
        if (0..3).any(|k| (p_dst[k] - dst.aabb[k]).abs() > dst.aabb[3 + k] + pad) {
            return;
        }
    }
    let is_bvh_dst = dst.bvh_target();
    let max_dist = if is_bvh_dst {
        mx(mx(0.0, qm), 0.25 * r_ref)
    } else {
        qm
    };
    let Some((mut dist, mut g_dst)) = query_target_dist_grad(m, dst, p_dst, max_dist, r_ref) else {
        return;
    };
    if !(dist < qm) {
        return;
    }
    // A seed of a distance field is brought onto the field's zero.
    if src.ty == GeomType::Sdf {
        let free_grad = !src.plugin;
        let mut gs = [0.0; 3];
        let phi_s = if free_grad {
            oct_dist_grad_from(
                src.octree().unwrap(),
                Some(&mut gs),
                x_src,
                MAXVAL,
                src_oct_hint,
            )
        } else {
            src.dist(m, x_src)
        };
        if is_bad(phi_s) {
            return;
        }
        if phi_s.abs() > 1e-4 * r_ref {
            let max_step = if h_local > MINVAL {
                0.5 * h_local
            } else {
                0.05 * r_ref
            };
            let Some(mut gs) = project_to_surface_from(
                m,
                src,
                &mut x_src,
                Some((phi_s, free_grad.then_some(gs))),
                r_ref,
                max_step,
                3,
                2e-4 * r_ref,
                src_oct_hint,
                true,
            ) else {
                return;
            };
            if valid3(gs) && normalize(&mut gs) >= MINVAL {
                n_src = gs;
            }
            p_dst = cull.map(x_src);
            let eff_qm = if buf.data.len() >= buf.cap && buf.worst_dist < qm {
                buf.worst_dist
            } else {
                qm
            };
            let qmax = if is_bvh_dst { max_dist } else { eff_qm };
            match query_target_dist_grad(m, dst, p_dst, qmax, r_ref) {
                Some((d2, g2)) if d2 < eff_qm => {
                    dist = d2;
                    g_dst = g2;
                }
                _ => return,
            }
        }
    }
    // Surfaces facing the same way do not touch (stricter against a
    // mesh's triangles, to leave out its side faces).
    let n_src_dst = mat_vec(&cull.rot, n_src);
    if dot(n_src_dst, g_dst) >= if is_bvh_dst { -0.25 } else { 0.25 } {
        return;
    }
    let mut sc = SdfSeed {
        pos: [0.0; 3],
        normal: [0.0; 3],
        dist: 0.0,
        x_src,
        n_src,
        h_local,
        side: is_side2 as usize,
        elem: usize::MAX,
    };
    set_seed_contact(&mut sc, dst, p_dst, g_dst, dist, is_side2);
    buf.push(sc);
}

/// `bvhSubtreeSample`: the first corner and the normal of the first
/// triangle under a node of a mesh's hierarchy.
fn bvh_subtree_sample(mesh: &super::mesh::MeshData, node: usize) -> Option<(V3, V3)> {
    let bvh = &mesh.bvh;
    let mut u = node as i32;
    let mut guard = 64;
    while u >= 0 && bvh.nodeid[u as usize] < 0 && guard > 0 {
        guard -= 1;
        let ch = bvh.child[u as usize];
        u = if ch[0] >= 0 { ch[0] } else { ch[1] };
    }
    if u < 0 || bvh.nodeid[u as usize] < 0 {
        return None;
    }
    let (tri, fnrm) = load_mesh_tri(mesh, bvh.nodeid[u as usize] as usize);
    Some((tri[0], fnrm?))
}

/// `octNodeZeroSample`: an octree node's centre moved onto the zero of
/// its corners' trilinear field, by the field's value and gradient there.
fn oct_node_zero_sample(b: &[f64; 6], cf: &[f64; 8]) -> Option<(V3, V3)> {
    let phi0 = 0.125 * (cf[0] + cf[1] + cf[2] + cf[3] + cf[4] + cf[5] + cf[6] + cf[7]);
    let inv_dx = 0.125 / mx(b[3], MINVAL);
    let inv_dy = 0.125 / mx(b[4], MINVAL);
    let inv_dz = 0.125 / mx(b[5], MINVAL);
    let g = [
        ((cf[1] - cf[0]) + (cf[3] - cf[2]) + (cf[5] - cf[4]) + (cf[7] - cf[6])) * inv_dx,
        ((cf[2] - cf[0]) + (cf[3] - cf[1]) + (cf[6] - cf[4]) + (cf[7] - cf[5])) * inv_dy,
        ((cf[4] - cf[0]) + (cf[5] - cf[1]) + (cf[6] - cf[2]) + (cf[7] - cf[3])) * inv_dz,
    ];
    let g2 = dot(g, g);
    if g2 < 1e-12 {
        return None;
    }
    let r_node = norm3([b[3], b[4], b[5]]);
    let step = clip(phi0 / g2, -r_node, r_node);
    let mut x = [0.0; 3];
    for i in 0..3 {
        x[i] = clip(b[i] - step * g[i], b[i] - b[3 + i], b[i] + b[3 + i]);
    }
    let inv_gn = 1.0 / g2.sqrt();
    Some((x, scl(g, inv_gn)))
}

/// `seedPrimitiveAgainstSdf`: a primitive's fixed pattern of surface
/// points — a spiral on a sphere or ellipsoid, a grid on each face of a
/// box, rings along and around the ends of a capsule or cylinder.
#[allow(clippy::too_many_arguments)]
fn seed_primitive_against_sdf(
    m: &Model,
    src: &SdfGeom,
    dst: &SdfGeom,
    cull: &BoxCull,
    r_ref: f64,
    margin: f64,
    n_polish: usize,
    is_side2: bool,
    buf: &mut SeedBuf,
) {
    let sz = m.geoms[src.g].size;
    let h_est = 0.25 * r_ref;
    let mut eval = |x: V3, n: V3| {
        eval_seed_against_target(
            m, src, dst, cull, x, n, h_est, r_ref, margin, n_polish, is_side2, 0, buf,
        );
    };
    match src.ty {
        GeomType::Sphere | GeomType::Ellipsoid => {
            let npts = 64;
            let ga = 2.39996322972865332;
            let ell = src.ty == GeomType::Ellipsoid;
            let rx = sz[0];
            let ry = if ell { sz[1] } else { sz[0] };
            let rz = if ell { sz[2] } else { sz[0] };
            for i in 0..npts {
                let z = 1.0 - 2.0 * (i as f64 + 0.5) / npts as f64;
                let rxy = mx(0.0, 1.0 - z * z).sqrt();
                let dir = [rxy * (ga * i as f64).cos(), rxy * (ga * i as f64).sin(), z];
                let x = [rx * dir[0], ry * dir[1], rz * dir[2]];
                let mut n = [
                    dir[0] / mx(rx, MINVAL),
                    dir[1] / mx(ry, MINVAL),
                    dir[2] / mx(rz, MINVAL),
                ];
                normalize(&mut n);
                eval(x, n);
            }
        }
        GeomType::Box => {
            let ng = 4;
            for axis in 0..3 {
                let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
                for sgn in [-1.0, 1.0] {
                    let mut n = [0.0; 3];
                    n[axis] = sgn;
                    for i in 0..ng {
                        for j in 0..ng {
                            let mut x = [0.0; 3];
                            x[axis] = sgn * sz[axis];
                            x[a1] = (-1.0 + 2.0 * i as f64 / (ng - 1) as f64) * sz[a1];
                            x[a2] = (-1.0 + 2.0 * j as f64 / (ng - 1) as f64) * sz[a2];
                            eval(x, n);
                        }
                    }
                }
            }
        }
        GeomType::Capsule | GeomType::Cylinder => {
            let cap = src.ty == GeomType::Capsule;
            let (r, hl) = (sz[0], sz[1]);
            let pi = std::f64::consts::PI;
            let (nring, nz) = (12, 5);
            for iz in 0..nz {
                let z = -hl + 2.0 * hl * iz as f64 / (nz - 1) as f64;
                for k in 0..nring {
                    let th = 2.0 * pi * k as f64 / nring as f64;
                    let n = [th.cos(), th.sin(), 0.0];
                    let x = [r * n[0], r * n[1], z];
                    eval(x, n);
                }
            }
            let s45 = 0.7071067811865475;
            for sgn in [-1.0, 1.0] {
                let npole = [0.0, 0.0, sgn];
                let xpole = [0.0, 0.0, sgn * (hl + if cap { r } else { 0.0 })];
                eval(xpole, npole);
                for k in 0..nring {
                    let th = 2.0 * pi * k as f64 / nring as f64;
                    let (c, s) = (th.cos(), th.sin());
                    let n = if cap {
                        [s45 * c, s45 * s, sgn * s45]
                    } else {
                        [0.0, 0.0, sgn]
                    };
                    let x = [
                        if cap { r * n[0] } else { r * c },
                        if cap { r * n[1] } else { r * s },
                        sgn * hl + if cap { r * n[2] } else { 0.0 },
                    ];
                    eval(x, n);
                }
            }
        }
        _ => {}
    }
}

/// `seedGeomAgainstTarget`: the seeds of `src`'s surface within reach of
/// `dst` — a mesh's triangles (the deepest of centroid and corners), a
/// primitive's pattern, an octree's zero crossings down to a depth, or a
/// plugin's marching-cubes triangles down to a size.
#[allow(clippy::too_many_arguments)]
fn seed_geom_against_target(
    m: &Model,
    src: &SdfGeom,
    dst: &SdfGeom,
    r_ref: f64,
    margin: f64,
    n_polish: usize,
    is_side2: bool,
    buf: &mut SeedBuf,
) {
    let h_target = r_ref / 12.0;
    let max_pad = if n_polish > 0 { 0.015 * r_ref } else { 0.0 };
    let aabb_pad = mx(0.0, margin)
        + if src.ty == GeomType::Mesh {
            0.0
        } else {
            max_pad
        };
    let cull = init_box_cull(src.pos, src.mat, dst, aabb_pad);

    // A triangle mesh: down its hierarchy, one seed a triangle.
    if src.ty == GeomType::Mesh {
        let Some(mesh) = src.mesh else { return };
        let bvh = &mesh.bvh;
        if bvh.nodeid.is_empty() {
            return;
        }
        let mut stk: Vec<usize> = vec![0];
        while let Some(u) = stk.pop() {
            if !cull.overlaps(&bvh.aabb[u]) {
                continue;
            }
            let fid = bvh.nodeid[u];
            if fid >= 0 {
                let (tri, fnrm) = load_mesh_tri(mesh, fid as usize);
                let Some(fnrm) = fnrm else { continue };
                let cen = [
                    (tri[0][0] + tri[1][0] + tri[2][0]) / 3.0,
                    (tri[0][1] + tri[1][1] + tri[2][1]) / 3.0,
                    (tri[0][2] + tri[1][2] + tri[2][2]) / 3.0,
                ];
                // The centroid first, so corners shared with a neighbour do not tie.
                let pts = [cen, tri[0], tri[1], tri[2]];
                let mut best_v = None;
                let mut best_d = margin;
                let pad = mx(0.0, margin);
                for (v, pt) in pts.iter().enumerate() {
                    let p_dst = cull.map(*pt);
                    if cull.active
                        && (0..3).any(|k| (p_dst[k] - dst.aabb[k]).abs() > dst.aabb[3 + k] + pad)
                    {
                        continue;
                    }
                    let dist = dst.dist(m, p_dst);
                    if !is_bad(dist) && dist < best_d {
                        best_d = dist;
                        best_v = Some(v);
                    }
                }
                if let Some(v) = best_v {
                    eval_seed_against_target(
                        m, src, dst, &cull, pts[v], fnrm, 0.0, r_ref, margin, 0, is_side2, 0, buf,
                    );
                }
                continue;
            }
            let [c0, c1] = bvh.child[u];
            if c0 >= 0 && stk.len() < MAX_TREE_STACK {
                stk.push(c0 as usize);
            }
            if c1 >= 0 && stk.len() < MAX_TREE_STACK {
                stk.push(c1 as usize);
            }
        }
        return;
    }

    // A primitive.
    if src.ty != GeomType::Sdf {
        seed_primitive_against_sdf(m, src, dst, &cull, r_ref, margin, n_polish, is_side2, buf);
        return;
    }

    // A mesh's octree: its nodes that the surface crosses.
    if !src.plugin {
        if let Some(o) = src.octree() {
            let mut stk: Vec<(usize, usize)> = vec![(0, 0)];
            while let Some((u, depth)) = stk.pop() {
                let b = &o.aabb[u];
                if !cull.overlaps(b) {
                    continue;
                }
                let cf = &o.coeff[u];
                let (mut cmin, mut cmax) = (cf[0], cf[0]);
                for j in 1..8 {
                    cmin = mn(cmin, cf[j]);
                    cmax = mx(cmax, cf[j]);
                }
                let r_node = norm3([b[3], b[4], b[5]]);
                if cmin > r_node || cmax < -r_node {
                    continue;
                }
                let ch = &o.child[u];
                let has_child = ch[0] >= 0;
                if !has_child || depth >= OCT_STOP_DEPTH {
                    if cmin <= 0.0
                        && cmax >= 0.0
                        && let Some((x_src, n_src)) = oct_node_zero_sample(b, cf)
                    {
                        let h_node = 2.0 * mx(b[3], mx(b[4], b[5]));
                        eval_seed_against_target(
                            m, src, dst, &cull, x_src, n_src, h_node, r_ref, margin, n_polish,
                            is_side2, u, buf,
                        );
                    }
                    continue;
                }
                for j in 0..8 {
                    if ch[j] >= 0 && stk.len() < MAX_TREE_STACK {
                        stk.push((ch[j] as usize, depth + 1));
                    }
                }
            }
            return;
        }
    }

    // A plugin's field: the triangles of its marching-cubes mesh.
    if let Some(mesh) = src.mesh
        && !mesh.bvh.nodeid.is_empty()
    {
        let bvh = &mesh.bvh;
        let mut stk: Vec<usize> = vec![0];
        while let Some(u) = stk.pop() {
            let b = &bvh.aabb[u];
            if !cull.overlaps(b) {
                continue;
            }
            let max_h = mx(b[3], mx(b[4], b[5]));
            let r_node = norm3([b[3], b[4], b[5]]);
            let [c0, c1] = bvh.child[u];
            if bvh.nodeid[u] >= 0 || (c0 < 0 && c1 < 0) || 2.0 * max_h <= h_target {
                if let Some((x_src, n_src)) = bvh_subtree_sample(mesh, u) {
                    let h_eff = mx(2.0 * max_h, 0.5 * h_target);
                    eval_seed_against_target(
                        m, src, dst, &cull, x_src, n_src, h_eff, r_ref, margin, n_polish, is_side2,
                        0, buf,
                    );
                }
                continue;
            }
            // A subtree whose centre is farther from the target than it
            // can reach is left out.
            if !dst.bvh_target() && r_node <= 0.35 * r_ref {
                let p_dst_c = cull.map([b[0], b[1], b[2]]);
                let d_c = dst.dist(m, p_dst_c);
                if !is_bad(d_c) && d_c > margin + 1.5 * r_node + max_pad {
                    continue;
                }
            }
            if c0 >= 0 && stk.len() < MAX_TREE_STACK {
                stk.push(c0 as usize);
            }
            if c1 >= 0 && stk.len() < MAX_TREE_STACK {
                stk.push(c1 as usize);
            }
        }
    }
}

/// `polishSeed`: the seed slid along its own surface, against the
/// target's gradient, by a step from the curvature the last step saw;
/// each step is projected back onto the surface and kept if it is deeper.
#[allow(clippy::too_many_arguments)]
fn polish_seed(
    m: &Model,
    src: &SdfGeom,
    dst: &SdfGeom,
    is_side2: bool,
    r_ref: f64,
    margin: f64,
    n_polish: usize,
    sc: &mut SdfSeed,
) {
    if n_polish == 0 || src.ty == GeomType::Mesh {
        return;
    }
    let h_s = if sc.h_local > MINVAL {
        sc.h_local
    } else {
        0.08 * r_ref
    };
    let tr_rad = 4.0 * h_s;
    let tr_rad2 = tr_rad * tr_rad;
    let is_bvh_dst = dst.bvh_target();
    let max_dist = if is_bvh_dst {
        mx(mx(margin + tr_rad, 0.0), 0.25 * r_ref)
    } else {
        MAXVAL
    };
    let face_lim = if is_bvh_dst { -0.25 } else { 0.25 };
    let cull = init_box_cull(src.pos, src.mat, dst, 0.0);

    let x_src0 = sc.x_src;
    let mut x_src = x_src0;
    let n_src0 = sc.n_src;
    let mut n_src = n_src0;
    let mut x_dst = cull.map(x_src);
    let Some((mut dist, mut g_dst)) = query_target_dist_grad(m, dst, x_dst, max_dist, r_ref) else {
        return;
    };
    let mut have_prev = false;
    let (mut prev_dir, mut prev_slope, mut prev_step) = ([0.0; 3], 0.0, 0.0);
    let src_free_grad = src.free_grad();

    for _ in 0..n_polish {
        let g_dst_src = mat_t_vec(&cull.rot, g_dst);
        let gn = dot(g_dst_src, n_src);
        let t_src = scl(add_scl(g_dst_src, n_src, -gn), -1.0);
        let t_norm = norm3(t_src);
        // Flat or aligned: stop, rather than jitter across octree seams.
        if t_norm < 1e-3 {
            break;
        }
        let dir_src = [t_src[0] / t_norm, t_src[1] / t_norm, t_src[2] / t_norm];
        let mut alpha = if have_prev && prev_step > POLISH_IMPROVE_EPS * r_ref {
            let curv = (dot(g_dst_src, prev_dir) - prev_slope) / prev_step;
            if curv > 1e-6 / r_ref {
                t_norm / curv
            } else {
                mn(tr_rad, 1.5 * prev_step)
            }
        } else {
            mn(0.4 * h_s, r_ref * t_norm)
        };
        alpha = clip(alpha, 1e-5 * h_s, tr_rad);

        let mut accepted = false;
        let mut bt = 0;
        while bt < 2 && !accepted {
            let a = alpha;
            bt += 1;
            alpha *= 0.4;
            let mut xc = add_scl(x_src, dir_src, a);
            let mut dx0 = sub(xc, x_src0);
            let d0_2 = dot(dx0, dx0);
            if d0_2 > tr_rad2 {
                xc = add_scl(x_src0, dx0, tr_rad / d0_2.sqrt());
            }
            let Some(mut nsc) = project_to_surface_from(
                m,
                src,
                &mut xc,
                None,
                r_ref,
                0.5 * h_s,
                2,
                2e-4 * r_ref,
                0,
                src_free_grad,
            ) else {
                continue;
            };
            dx0 = sub(xc, x_src0);
            if dot(dx0, dx0) > 1.25 * tr_rad2 {
                continue;
            }
            let xdc = cull.map(xc);
            let Some((dc, gdc)) = query_target_dist_grad(m, dst, xdc, max_dist, r_ref) else {
                continue;
            };
            if !(dc < dist - POLISH_IMPROVE_EPS * r_ref) {
                continue;
            }
            if !src_free_grad {
                nsc = src.grad(m, xc);
            }
            if !valid3(nsc) || normalize(&mut nsc) < MINVAL || dot(nsc, n_src0) < 0.25 {
                continue;
            }
            let nsc_dst = mat_vec(&cull.rot, nsc);
            if dot(nsc_dst, gdc) >= face_lim {
                continue;
            }
            let moved = sub(xc, x_src);
            prev_step = norm3(moved);
            if prev_step > MINVAL {
                prev_dir = scl(moved, 1.0 / prev_step);
                prev_slope = dot(g_dst_src, prev_dir);
                have_prev = true;
            }
            x_src = xc;
            n_src = nsc;
            x_dst = xdc;
            g_dst = gdc;
            dist = dc;
            accepted = true;
        }
        if !accepted {
            break;
        }
    }
    set_seed_contact(sc, dst, x_dst, g_dst, dist, is_side2);
}

/// `closestPointTriangle` (Ericson, 5.1.5): the point of triangle
/// `abc` nearest `p`, and the feature it lies on (0 the face, 1–3 an
/// edge, 4–6 a corner).
fn closest_point_triangle(p: V3, a: V3, b: V3, c: V3) -> (V3, usize) {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, 4);
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, 5);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 < 0.0 {
        let v = d1 / (d1 - d3);
        return (add_scl(a, ab, v), 1);
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, 6);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 < 0.0 {
        let w = d2 / (d2 - d6);
        return (add_scl(a, ac, w), 3);
    }
    let va = d3 * d6 - d5 * d4;
    let denom_bc = (d4 - d3) + (d5 - d6);
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 && denom_bc > 0.0 {
        let w = (d4 - d3) / denom_bc;
        let bc = sub(c, b);
        return (add_scl(b, bc, w), 2);
    }
    let sum = va + vb + vc;
    if sum <= 0.0 {
        return (a, 4);
    }
    let denom = 1.0 / sum;
    let v = vb * denom;
    let w = vc * denom;
    (
        [
            a[0] + ab[0] * v + ac[0] * w,
            a[1] + ab[1] * v + ac[1] * w,
            a[2] + ab[2] * v + ac[2] * w,
        ],
        0,
    )
}

/// `pointBoxDist2`.
fn point_box_dist2(p: V3, b: &[f64; 6]) -> f64 {
    let mut d2 = 0.0;
    for i in 0..3 {
        let d = (p[i] - b[i]).abs() - b[3 + i];
        if d > 0.0 {
            d2 += d * d;
        }
    }
    d2
}

/// `meshClosestSignedPoint`: the signed distance from `p` to a mesh's
/// triangles, through their hierarchy, and the outward normal there —
/// the triangles meeting at the closest point, weighted by their angle at
/// it (Bærentzen–Aanæs).
fn mesh_closest_signed_point(
    mesh: &super::mesh::MeshData,
    p: V3,
    max_dist: f64,
    r_ref: f64,
) -> Option<(f64, V3)> {
    let bvh = &mesh.bvh;
    if bvh.nodeid.is_empty() {
        return None;
    }
    let mut best_d2 = max_dist * max_dist;
    let eps_q = 1e-5 * r_ref;
    let eps_q2 = eps_q * eps_q;
    let mut eps_d2 = 1e-6 * best_d2 + 2.0 * max_dist * eps_q + eps_q2;
    let mut best_q = [0.0; 3];
    let mut best_n = [0.0; 3];
    let mut best_feat = usize::MAX;
    let mut best_count = 0;

    let mut stk: Vec<usize> = Vec::new();
    if point_box_dist2(p, &bvh.aabb[0]) <= best_d2 + eps_d2 {
        stk.push(0);
    }
    while let Some(u) = stk.pop() {
        if point_box_dist2(p, &bvh.aabb[u]) > best_d2 + eps_d2 {
            continue;
        }
        let fid = bvh.nodeid[u];
        if fid >= 0 {
            let (tri, fnrm) = load_mesh_tri(mesh, fid as usize);
            let (q, feat) = closest_point_triangle(p, tri[0], tri[1], tri[2]);
            let diff = sub(p, q);
            let d2 = dot(diff, diff);
            if d2 > best_d2 + eps_d2 {
                continue;
            }
            let Some(fnrm) = fnrm else { continue };
            // The corner's angle when the closest point is at a corner.
            let mut w = 1.0;
            let mut corner = None;
            for vi in 0..3 {
                let dv = sub(q, tri[vi]);
                if dot(dv, dv) <= eps_q2 {
                    corner = Some(vi);
                    break;
                }
            }
            if let Some(corner) = corner {
                let (i1, i2) = ((corner + 1) % 3, (corner + 2) % 3);
                let mut u1 = sub(tri[i1], tri[corner]);
                let mut u2 = sub(tri[i2], tri[corner]);
                if normalize(&mut u1) >= MINVAL && normalize(&mut u2) >= MINVAL {
                    w = clip(dot(u1, u2), -1.0, 1.0).acos();
                }
            }
            let dq = sub(q, best_q);
            if best_count > 0 && d2 >= best_d2 - eps_d2 && dot(dq, dq) <= eps_q2 {
                for k in 0..3 {
                    best_n[k] += fnrm[k] * w;
                }
                best_count += 1;
                if d2 < best_d2 {
                    best_d2 = d2;
                    eps_d2 = 1e-6 * best_d2 + 2.0 * best_d2.sqrt() * eps_q + eps_q2;
                }
            } else if best_count == 0 || d2 < best_d2 {
                best_d2 = d2;
                eps_d2 = 1e-6 * best_d2 + 2.0 * best_d2.sqrt() * eps_q + eps_q2;
                best_q = q;
                best_n = scl(fnrm, w);
                best_feat = feat;
                best_count = 1;
            }
            continue;
        }
        let [c0, c1] = bvh.child[u];
        let d0 = if c0 >= 0 {
            point_box_dist2(p, &bvh.aabb[c0 as usize])
        } else {
            MAXVAL
        };
        let d1 = if c1 >= 0 {
            point_box_dist2(p, &bvh.aabb[c1 as usize])
        } else {
            MAXVAL
        };
        // The farther child first, so the nearer is taken first.
        let (far_c, near_c) = if d0 <= d1 { (c1, c0) } else { (c0, c1) };
        let (far_d, near_d) = if d0 <= d1 { (d1, d0) } else { (d0, d1) };
        if far_c >= 0 && far_d <= best_d2 + eps_d2 && stk.len() < MAX_TREE_STACK {
            stk.push(far_c as usize);
        }
        if near_c >= 0 && near_d <= best_d2 + eps_d2 && stk.len() < MAX_TREE_STACK {
            stk.push(near_c as usize);
        }
    }
    if best_count == 0 || normalize(&mut best_n) < MINVAL {
        return None;
    }
    let diff = sub(p, best_q);
    let dt = dot(diff, best_n);
    // Past the rim of an open sheet (one triangle, off its face): nothing.
    if best_count == 1 && best_feat != 0 {
        let tang = add_scl(diff, best_n, -dt);
        if norm3(tang) > 1e-5 * r_ref {
            return None;
        }
    }
    let dabs = best_d2.sqrt();
    Some((if dt >= 0.0 { dabs } else { -dabs }, best_n))
}

/// `reduceSeedsFPS`: seeds deepest first, one kept of those within
/// `r_merge` with like normals; if more than `k_max` are left, the deepest
/// and then each time the one farthest from those chosen.
fn reduce_seeds_fps(seeds: &[SdfSeed], r_merge: f64, k_max: usize) -> Vec<usize> {
    let n_in = seeds.len().min(MAX_SDF_SEEDS);
    if n_in == 0 || k_max == 0 {
        return Vec::new();
    }
    let r2 = r_merge * r_merge;
    // Insertion sort by depth, as MuJoCo orders equal ones.
    let mut order = vec![0usize; n_in];
    for i in 0..n_in {
        let mut j = i;
        while j > 0 && seeds[order[j - 1]].dist > seeds[i].dist {
            order[j] = order[j - 1];
            j -= 1;
        }
        order[j] = i;
    }
    let mut kept: Vec<usize> = Vec::new();
    for &idx in &order {
        let mut merged = false;
        for &k in &kept {
            if merged {
                break;
            }
            let dpos = sub(seeds[idx].pos, seeds[k].pos);
            merged = dot(dpos, dpos) <= r2 && dot(seeds[idx].normal, seeds[k].normal) >= 0.90;
        }
        if !merged {
            kept.push(idx);
        }
    }
    let nkept = kept.len();
    if nkept <= k_max {
        return kept;
    }
    let mut used = vec![false; nkept];
    let mut min_d2 = vec![MAXVAL; nkept];
    let mut out = Vec::new();
    let mut best: Option<usize> = Some(0);
    while out.len() < k_max
        && let Some(b) = best
    {
        used[b] = true;
        out.push(kept[b]);
        let mut next = None;
        let mut next_d2 = -1.0;
        for i in 1..nkept {
            if used[i] {
                continue;
            }
            let dpos = sub(seeds[kept[i]].pos, seeds[kept[b]].pos);
            let d2 = dot(dpos, dpos);
            if d2 < min_d2[i] {
                min_d2[i] = d2;
            }
            if min_d2[i] > next_d2 {
                next_d2 = min_d2[i];
                next = Some(i);
            }
        }
        best = next;
    }
    out
}

/// `selectPolishCandidates`: the seeds to polish — those inside the
/// margin first (moved to the front of `raw`), then a few of the near ones.
fn select_polish_candidates(
    raw: &mut [SdfSeed],
    margin: f64,
    r_merge: f64,
    k_max: usize,
) -> Vec<SdfSeed> {
    let nraw = raw.len();
    let mut nraw_act = 0;
    for i in 0..nraw {
        if raw[i].dist < margin {
            if i != nraw_act {
                raw.swap(nraw_act, i);
            }
            nraw_act += 1;
        }
    }
    let mut cand = Vec::new();
    if nraw_act > 0 {
        for i in reduce_seeds_fps(&raw[..nraw_act], r_merge, MAX_SDF_CAND.min(k_max + 8)) {
            cand.push(raw[i]);
        }
    }
    let ncand = cand.len() as i64;
    let near_budget = 12.min((MAX_SDF_CAND as i64 - ncand).min(0.max(k_max as i64 - ncand + 4)));
    if nraw > nraw_act && near_budget > 0 {
        for i in reduce_seeds_fps(&raw[nraw_act..], r_merge, near_budget as usize) {
            cand.push(raw[nraw_act + i]);
        }
    }
    cand
}

/// `reduceAndEmit`: the seeds thinned to `k_max`, and those within the
/// margin and apart on the surface made contacts.
fn reduce_and_emit(
    seeds: &[SdfSeed],
    margin: f64,
    tol: f64,
    r_merge: f64,
    k_max: usize,
) -> Vec<SdfContact> {
    reduce_and_emit_elem(seeds, margin, tol, r_merge, k_max)
        .into_iter()
        .map(|(c, _)| c)
        .collect()
}

/// `reduceAndEmit` with each contact's flex element.
fn reduce_and_emit_elem(
    seeds: &[SdfSeed],
    margin: f64,
    tol: f64,
    r_merge: f64,
    k_max: usize,
) -> Vec<(SdfContact, usize)> {
    let k_max = k_max.min(MAXCONPAIR);
    let mut seen: Vec<V3> = Vec::new();
    let mut out = Vec::new();
    for i in reduce_seeds_fps(seeds, r_merge, k_max) {
        if out.len() >= MAXCONPAIR {
            break;
        }
        let sc = &seeds[i];
        if is_bad(sc.dist) || sc.dist > margin {
            continue;
        }
        let mut nrm = sc.normal;
        if !valid3(nrm) || normalize(&mut nrm) < MINVAL {
            continue;
        }
        // The point on the surface, before the half-depth shift.
        let surf = add_scl(sc.pos, nrm, -0.5 * sc.dist);
        if seen.iter().any(|s| norm3(sub(surf, *s)) < tol) {
            continue;
        }
        seen.push(surf);
        out.push((
            SdfContact {
                dist: sc.dist,
                pos: sc.pos,
                normal: nrm,
            },
            sc.elem,
        ));
    }
    out
}

/// `minTangentHalfWidth`: the least half-width of the geom's box across
/// the plane orthogonal to the normal.
fn min_tangent_half_width(sg: &SdfGeom, n_world: V3) -> f64 {
    if sg.ty == GeomType::Plane {
        return MAXVAL;
    }
    let n = mat_t_vec(sg.mat, n_world);
    let h = [sg.aabb[3], sg.aabb[4], sg.aabb[5]];
    let mut wmin = if sg.rbound > MINVAL {
        sg.rbound
    } else {
        MAXVAL
    };
    for k in 0..3 {
        let (i1, i2) = ((k + 1) % 3, (k + 2) % 3);
        let len = (n[i1] * n[i1] + n[i2] * n[i2]).sqrt();
        if len > 1e-4 {
            let w = (n[i2].abs() * h[i1] + n[i1].abs() * h[i2]) / len;
            wmin = mn(wmin, w);
        }
    }
    wmin
}

/// `collideSdfPair` (`mjc_SDF`, `mjc_MeshSDF`): `g2` an `sdf` geom, `g1` a
/// primitive, a mesh or another; each one's surface seeded against the
/// other's field, the candidates polished `sdf_iterations` times (three
/// at most), and reduced to the pair's contacts.
pub fn collide_sdf_pair(m: &Model, d: &Data, g1: usize, g2: usize, margin: f64) -> Vec<SdfContact> {
    let sg1 = init_sdf_geom(m, d, g1);
    let sg2 = init_sdf_geom(m, d, g2);

    // The boxes must overlap, seen from geom 1.
    let cull = init_box_cull(sg2.pos, sg2.mat, &sg1, mx(0.0, margin));
    if !cull.overlaps(&sg2.aabb) {
        return Vec::new();
    }
    let mut r_ref = if sg1.rbound > 0.0 && sg2.rbound > 0.0 {
        mn(sg1.rbound, sg2.rbound)
    } else {
        mx(sg1.rbound, sg2.rbound)
    };
    if r_ref < MINVAL {
        r_ref = 1.0;
    }
    let n_polish = m.opt.sdf_iterations.min(MAX_SDF_POLISH);
    let tol = contact_tol(sg1.rbound, sg2.rbound);
    let mut r_merge = mx(tol, 0.03 * r_ref);

    // Half the seed pool a side, so neither crowds out the other.
    let half_cap = MAX_SDF_SEEDS / 2;
    let mut buf1 = SeedBuf::new(half_cap);
    seed_geom_against_target(m, &sg1, &sg2, r_ref, margin, n_polish, false, &mut buf1);
    let mut buf2 = SeedBuf::new(half_cap);
    seed_geom_against_target(m, &sg2, &sg1, r_ref, margin, n_polish, true, &mut buf2);
    let mut raw = buf1.data;
    raw.extend(buf2.data);
    if raw.is_empty() {
        return Vec::new();
    }
    let mut best_i = 0;
    for i in 1..raw.len() {
        if raw[i].dist < raw[best_i].dist {
            best_i = i;
        }
    }
    let w_tan = mn(
        min_tangent_half_width(&sg1, raw[best_i].normal),
        min_tangent_half_width(&sg2, raw[best_i].normal),
    );
    if w_tan < MAXVAL {
        r_merge = mx(tol, mn(r_merge, 0.8 * w_tan));
    }
    if n_polish == 0 {
        return reduce_and_emit(&raw, margin, tol, r_merge, MAXCONPAIR);
    }
    let cand = select_polish_candidates(&mut raw, margin, r_merge, MAXCONPAIR);
    let mut active = Vec::new();
    for mut sc in cand {
        let (src, dst) = if sc.side != 0 {
            (&sg2, &sg1)
        } else {
            (&sg1, &sg2)
        };
        polish_seed(m, src, dst, sc.side != 0, r_ref, margin, n_polish, &mut sc);
        if !is_bad(sc.dist) && sc.dist < margin {
            active.push(sc);
        }
    }
    if active.is_empty() {
        return Vec::new();
    }
    reduce_and_emit(&active, margin, tol, r_merge, MAXCONPAIR)
}

/// `kTetFaces`: the corners of an element's triangular faces.
const TET_FACES: [[usize; 3]; 4] = [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];

/// `evalFlexElem`: one element (a triangle or a tetrahedron) of flex `f`
/// against `sg`'s field: its corners and its faces' centroids measured,
/// the deepest kept as the element's seed when within the margin (and a
/// pad when it will be polished).
#[allow(clippy::too_many_arguments)]
fn eval_flex_elem(
    m: &Model,
    sg: &SdfGeom,
    f: &super::flex::Flex,
    vertxpos: &[V3],
    elem_idx: usize,
    r_ref: f64,
    margin: f64,
    n_polish: usize,
    buf: &mut SeedBuf,
) -> bool {
    let dim = f.dim;
    if dim == 3 && (f.elemlayer[elem_idx] as i64) >= f.exact.activelayers as i64 {
        return false;
    }
    let edata = &f.elem[elem_idx * (dim + 1)..(elem_idx + 1) * (dim + 1)];
    let mut v = [[0.0; 3]; 4];
    let mut cen = [[0.0; 3]; 4];
    for i in 0..=dim {
        v[i] = mat_t_vec(sg.mat, sub(vertxpos[edata[i]], sg.pos));
    }

    // The corners, then the faces' centroids; the deepest of them.
    let mut best_d = MAXVAL;
    let mut best_x = [0.0; 3];
    let mut vdist = [MAXVAL; 4];
    let mut best_fi = 0;
    let mut best_vi: Option<usize> = None;
    for i in 0..=dim {
        let dist = sg.dist(m, v[i]);
        if !is_bad(dist) {
            vdist[i] = dist;
            if dist < best_d {
                best_d = dist;
                best_x = v[i];
                best_vi = Some(i);
            }
        }
    }
    if let (3, Some(bv)) = (dim, best_vi) {
        // The face that leaves out the shallowest corner.
        let mut worst = if bv == 0 { 1 } else { 0 };
        for i in 0..4 {
            if i != bv && vdist[i] > vdist[worst] {
                worst = i;
            }
        }
        best_fi = 3 - worst;
    }
    let nfaces = if dim == 3 { 4 } else { 1 };
    for fi in 0..nfaces {
        let face = TET_FACES[fi];
        for k in 0..3 {
            cen[fi][k] = (v[face[0]][k] + v[face[1]][k] + v[face[2]][k]) / 3.0;
        }
        let dist = sg.dist(m, cen[fi]);
        if !is_bad(dist) && dist < best_d {
            best_d = dist;
            best_x = cen[fi];
            best_fi = fi;
        }
    }

    let mut pad_tri = 0.0;
    if n_polish > 0 {
        let face = TET_FACES[best_fi];
        let mut r2 = 0.0;
        for i in 0..3 {
            let dv = sub(v[face[i]], cen[best_fi]);
            r2 = mx(r2, dot(dv, dv));
        }
        pad_tri = mn(r2.sqrt(), 0.25 * r_ref);
    }
    if is_bad(best_d) || !(best_d < margin + pad_tri) {
        return false;
    }

    let mut g_sdf = sg.grad(m, best_x);
    if !valid3(g_sdf) || normalize(&mut g_sdf) < MINVAL {
        return false;
    }
    let mut sc = SdfSeed {
        pos: [0.0; 3],
        normal: [0.0; 3],
        dist: 0.0,
        x_src: best_x,
        n_src: [0.0; 3],
        h_local: pad_tri,
        side: best_fi,
        elem: elem_idx,
    };
    set_seed_contact(&mut sc, sg, best_x, g_sdf, best_d, true);
    buf.push(sc);
    true
}

/// `polishFlexSeed`: the seed walked down `sg`'s field on its element's
/// face, each step projected back onto the triangle and kept only when
/// it goes deeper.
fn polish_flex_seed(
    m: &Model,
    sg: &SdfGeom,
    f: &super::flex::Flex,
    vertxpos: &[V3],
    n_polish: usize,
    r_ref: f64,
    sc: &mut SdfSeed,
) {
    let dim = f.dim;
    let edata = &f.elem[sc.elem * (dim + 1)..(sc.elem + 1) * (dim + 1)];
    let face = TET_FACES[sc.side];
    let mut tri = [[0.0; 3]; 3];
    for i in 0..3 {
        tri[i] = mat_t_vec(sg.mat, sub(vertxpos[edata[face[i]]], sg.pos));
    }
    let e01 = sub(tri[1], tri[0]);
    let e02 = sub(tri[2], tri[0]);
    let h_tri = mx(norm3(e01), norm3(e02));
    if h_tri < MINVAL {
        return;
    }

    let mut x = sc.x_src;
    let mut dist = sc.dist;
    for _ in 0..n_polish {
        let g = sg.grad(m, x);
        let g_norm = if valid3(g) { norm3(g) } else { 0.0 };
        if g_norm < MINVAL {
            break;
        }
        let mut alpha = mn(0.5 * h_tri, mx(dist.abs(), 0.1 * h_tri));
        let mut accepted = false;
        for _ in 0..3 {
            let trial = add_scl(x, g, -alpha / g_norm);
            let (proj, _) = closest_point_triangle(trial, tri[0], tri[1], tri[2]);
            let dc = sg.dist(m, proj);
            if !is_bad(dc) && dc < dist - POLISH_IMPROVE_EPS * r_ref {
                x = proj;
                dist = dc;
                accepted = true;
                break;
            }
            alpha *= 0.35;
        }
        if !accepted {
            break;
        }
    }

    let mut g = sg.grad(m, x);
    if valid3(g) && normalize(&mut g) >= MINVAL {
        set_seed_contact(sc, sg, x, g, dist, true);
    }
}

/// A flex of particles, triangles or tetrahedra against an SDF geom
/// (`mjc_FlexSDF`): each particle's centre measured in the field; or
/// down the flex's hierarchy, each element seeded by its deepest point,
/// the candidates polished and reduced as a pair of geoms' are. The
/// contacts' normals point out of the field, each with its element.
pub fn flex_sdf(m: &Model, d: &Data, g: usize, fi: usize, margin: f64) -> Vec<(SdfContact, usize)> {
    let f = &m.flexes[fi];
    let dim = f.dim;
    if dim != 0 && dim != 2 && dim != 3 {
        return Vec::new();
    }
    let sg = init_sdf_geom(m, d, g);
    let vertxpos = &d.flexvert_xpos[fi];

    // Particles: the field at every particle's centre, without the cap
    // on a pair's contacts.
    if dim == 0 {
        let gbody = m.geoms[g].body;
        let radius = f.radius;
        let cutoff = radius + margin;
        let mut out = Vec::new();
        for (e, &v) in f.elem.iter().enumerate() {
            if gbody == f.vertbody[v] {
                continue;
            }
            let vp = vertxpos[v];
            let x = mat_t_vec(sg.mat, sub(vp, sg.pos));
            let sd = sg.dist(m, x);
            if sd > cutoff {
                continue;
            }
            let mut grad = sg.grad(m, x);
            let glen = normalize(&mut grad);
            if !(glen >= MINVAL) {
                continue;
            }
            // The normal points out of the field, from the geom to the flex.
            let normal = mat_vec(sg.mat, grad);
            let dist = sd - radius;
            let pos = add_scl(vp, normal, -(radius + 0.5 * dist));
            out.push((SdfContact { dist, pos, normal }, e));
        }
        return out;
    }

    // The flex's bounding radius, so that a fine cloth on a large field
    // keeps a fitting merge radius.
    let has_bvh = !f.bvh.nodeid.is_empty();
    let mut flex_r = 0.0;
    if has_bvh {
        let root = &d.flex_bvh[fi][0];
        flex_r = norm3([root[3], root[4], root[5]]);
    } else if !vertxpos.is_empty() {
        let mut vmin = vertxpos[0];
        let mut vmax = vertxpos[0];
        for p in &vertxpos[1..] {
            for k in 0..3 {
                vmin[k] = mn(vmin[k], p[k]);
                vmax[k] = mx(vmax[k], p[k]);
            }
        }
        flex_r = 0.5 * norm3(sub(vmin, vmax));
    }
    let mut r_ref = if sg.rbound > MINVAL && flex_r > MINVAL {
        mn(sg.rbound, flex_r)
    } else {
        mx(sg.rbound, flex_r)
    };
    if r_ref < MINVAL {
        r_ref = 1.0;
    }
    let n_polish = m.opt.sdf_iterations.min(MAX_SDF_POLISH);
    let tol = contact_tol(sg.rbound, flex_r);
    let mut r_merge = mx(tol, 0.03 * r_ref);

    let mut buf = SeedBuf::new(MAX_SDF_SEEDS);
    if !has_bvh {
        for e in 0..f.elem.len() / (dim + 1) {
            eval_flex_elem(m, &sg, f, vertxpos, e, r_ref, margin, n_polish, &mut buf);
        }
    } else {
        // The hierarchy's boxes are in the world frame.
        let world_mat = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let cull = init_box_cull([0.0; 3], &world_mat, &sg, mx(0.0, margin));
        let bvh = &d.flex_bvh[fi];
        let mut stk: Vec<usize> = vec![0];
        while let Some(u) = stk.pop() {
            if !cull.overlaps(&bvh[u]) {
                continue;
            }
            if f.bvh.nodeid[u] >= 0 {
                eval_flex_elem(
                    m,
                    &sg,
                    f,
                    vertxpos,
                    f.bvh.nodeid[u] as usize,
                    r_ref,
                    margin,
                    n_polish,
                    &mut buf,
                );
                continue;
            }
            let [c0, c1] = f.bvh.child[u];
            if c0 >= 0 && stk.len() < MAX_TREE_STACK {
                stk.push(c0 as usize);
            }
            if c1 >= 0 && stk.len() < MAX_TREE_STACK {
                stk.push(c1 as usize);
            }
        }
    }

    let mut raw = buf.data;
    if raw.is_empty() {
        return Vec::new();
    }
    let mut best_i = 0;
    for i in 1..raw.len() {
        if raw[i].dist < raw[best_i].dist {
            best_i = i;
        }
    }
    let w_tan = min_tangent_half_width(&sg, raw[best_i].normal);
    if w_tan < MAXVAL {
        r_merge = mx(tol, mn(r_merge, 0.8 * w_tan));
    }
    if n_polish == 0 {
        return reduce_and_emit_elem(&raw, margin, tol, r_merge, MAXCONPAIR);
    }
    let cand = select_polish_candidates(&mut raw, margin, r_merge, MAXCONPAIR);
    let mut active = Vec::new();
    for mut sc in cand {
        polish_flex_seed(m, &sg, f, vertxpos, n_polish, r_ref, &mut sc);
        if !is_bad(sc.dist) && sc.dist < margin {
            active.push(sc);
        }
    }
    if active.is_empty() {
        return Vec::new();
    }
    reduce_and_emit_elem(&active, margin, tol, r_merge, MAXCONPAIR)
}
