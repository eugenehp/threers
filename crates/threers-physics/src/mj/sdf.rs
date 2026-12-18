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

/// The fields one query combines (`mjtSDFType`).
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Single,
    Intersection,
    Midsurface,
    Collision,
}

/// What is queried (`mjSDF`): one geom's field, or two — the second seen
/// through `relpos`, `relmat` — combined.
struct Sdf<'a> {
    m: &'a Model,
    geom: [usize; 2],
    ty: [GeomType; 2],
    relpos: V3,
    relmat: M3,
    kind: Kind,
}

fn octree(m: &Model, g: usize) -> &Octree {
    m.geoms[g]
        .mesh
        .as_ref()
        .and_then(|mesh| mesh.octree.as_ref())
        .expect("an sdf geom's mesh has its octree")
}

/// `boxProjection`: the distance outside `box`, `point` pulled just inside;
/// inside, the (negative) depth.
fn box_projection(point: &mut V3, b: &[f64; 6]) -> f64 {
    let r = [point[0] - b[0], point[1] - b[1], point[2] - b[2]];
    let q = [r[0].abs() - b[3], r[1].abs() - b[4], r[2].abs() - b[5]];
    let eps = 1e-6;
    if q[0] <= 0.0 && q[1] <= 0.0 && q[2] <= 0.0 {
        return q[0].max(q[1].max(q[2]));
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
        }
    }
    dist_sqr.sqrt()
}

/// `findOct`: the leaf holding `p`, and its trilinear weights or their
/// gradients.
fn find_oct(o: &Octree, p: V3, w: Option<&mut [f64; 8]>, dw: Option<&mut [[f64; 3]; 8]>) -> usize {
    let eps = 1e-8;
    let mut node = 0usize;
    for _ in 0..100 {
        let a = &o.aabb[node];
        let vmin = [a[0] - a[3], a[1] - a[4], a[2] - a[5]];
        let vmax = [a[0] + a[3], a[1] + a[4], a[2] + a[5]];
        if (0..3).any(|k| p[k] + eps < vmin[k] || p[k] - eps > vmax[k]) {
            continue;
        }
        let c = [
            (p[0] - vmin[0]) / (vmax[0] - vmin[0]),
            (p[1] - vmin[1]) / (vmax[1] - vmin[1]),
            (p[2] - vmin[2]) / (vmax[2] - vmin[2]),
        ];
        if o.child[node].iter().all(|&k| k == -1) {
            let f = |j: usize, bit: usize, k: usize| if j & bit != 0 { c[k] } else { 1.0 - c[k] };
            let sg = |j: usize, bit: usize| if j & bit != 0 { 1.0 } else { -1.0 };
            if let Some(w) = w {
                for j in 0..8 {
                    w[j] = f(j, 1, 0) * f(j, 2, 1) * f(j, 4, 2);
                }
            }
            if let Some(dw) = dw {
                for j in 0..8 {
                    dw[j][0] = sg(j, 1) * f(j, 2, 1) * f(j, 4, 2);
                    dw[j][1] = f(j, 1, 0) * sg(j, 2) * f(j, 4, 2);
                    dw[j][2] = f(j, 1, 0) * f(j, 2, 1) * sg(j, 4);
                }
            }
            return node;
        }
        let x = (c[0] >= 0.5) as usize;
        let y = (c[1] >= 0.5) as usize;
        let z = (c[2] >= 0.5) as usize;
        node = o.child[node][4 * z + 2 * y + x] as usize;
    }
    panic!("octree node not found");
}

/// `oct_distance`.
fn oct_distance(o: &Octree, p: V3) -> f64 {
    let mut point = p;
    let box_dist = box_projection(&mut point, &o.aabb[0]);
    let mut w = [0.0; 8];
    let node = find_oct(o, point, Some(&mut w), None);
    let mut sdf = 0.0;
    for i in 0..8 {
        sdf += w[i] * o.coeff[node][i];
    }
    if box_dist > 0.0 {
        sdf + box_dist
    } else {
        sdf
    }
}

/// `oct_gradient`: exact inside the octree, finite differences outside.
fn oct_gradient(o: &Octree, point: V3) -> V3 {
    let mut p = point;
    if box_projection(&mut p, &o.aabb[0]) <= 0.0 {
        let mut dw = [[0.0; 3]; 8];
        let node = find_oct(o, p, None, Some(&mut dw));
        let mut g = [0.0; 3];
        for i in 0..8 {
            for k in 0..3 {
                g[k] += dw[i][k] * o.coeff[node][i];
            }
        }
        return g;
    }
    let eps = 1e-8;
    let d0 = oct_distance(o, point);
    let dx = oct_distance(o, [point[0] + eps, point[1], point[2]]);
    let dy = oct_distance(o, [point[0], point[1] + eps, point[2]]);
    let dz = oct_distance(o, [point[0], point[1], point[2] + eps]);
    [(dx - d0) / eps, (dy - d0) / eps, (dz - d0) / eps]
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

/// `geomGradient`.
fn geom_gradient(m: &Model, g: usize, ty: GeomType, x: V3) -> V3 {
    let size = m.geoms[g].size;
    match ty {
        GeomType::Plane => [0.0, 0.0, 1.0],
        GeomType::Sphere => {
            let c = norm3(x);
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
                for i in 0..3 {
                    g[i] = if a[i] > 0.0 {
                        b[i] / c * x[i] / x[i].abs()
                    } else {
                        0.0
                    };
                }
                g
            }
        }
        GeomType::Capsule => {
            let a = [x[0], x[1], x[2] - x[2].clamp(-size[1], size[1])];
            let c = norm3(a);
            [a[0] / c, a[1] / c, a[2] / c]
        }
        GeomType::Ellipsoid => {
            let a = [x[0] / size[0], x[1] / size[1], x[2] / size[2]];
            let b = [a[0] / size[0], a[1] / size[1], a[2] / size[2]];
            let k0 = norm3(a);
            let k1 = norm3(b);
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
            if a[j] < 0.0 {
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

impl Sdf<'_> {
    fn other(&self, x: V3) -> V3 {
        add(mat_vec(&self.relmat, x), self.relpos)
    }

    fn one(&self, i: usize, x: V3) -> f64 {
        geom_distance(self.m, self.geom[i], self.ty[i], x)
    }

    fn grad(&self, i: usize, x: V3) -> V3 {
        geom_gradient(self.m, self.geom[i], self.ty[i], x)
    }

    /// `mjc_distance`.
    fn distance(&self, x: V3) -> f64 {
        match self.kind {
            Kind::Single => self.one(0, x),
            Kind::Intersection => {
                let y = self.other(x);
                self.one(0, x).max(self.one(1, y))
            }
            Kind::Midsurface => {
                let y = self.other(x);
                self.one(0, x) - self.one(1, y)
            }
            Kind::Collision => {
                let y = self.other(x);
                let a = self.one(0, x);
                let b = self.one(1, y);
                a + b + a.max(b).abs()
            }
        }
    }

    /// `mjc_gradient`.
    fn gradient(&self, x: V3) -> V3 {
        match self.kind {
            Kind::Single => self.grad(0, x),
            Kind::Intersection => {
                let y = self.other(x);
                if self.one(0, x) > self.one(1, y) {
                    self.grad(0, x)
                } else {
                    mat_t_vec(&self.relmat, self.grad(1, y))
                }
            }
            Kind::Midsurface => {
                let y = self.other(x);
                let mut g1 = self.grad(0, x);
                normalize(&mut g1);
                let mut g2 = mat_t_vec(&self.relmat, self.grad(1, y));
                normalize(&mut g2);
                let mut g = sub(g1, g2);
                normalize(&mut g);
                g
            }
            Kind::Collision => {
                let y = self.other(x);
                let a = self.one(0, x);
                let b = self.one(1, y);
                let g1 = self.grad(0, x);
                let g2 = mat_t_vec(&self.relmat, self.grad(1, y));
                let mut g = add(g1, g2);
                let s = if a.max(b) > 0.0 { 1.0 } else { -1.0 };
                let h = if a > b { g1 } else { g2 };
                for k in 0..3 {
                    g[k] += h[k] * s;
                }
                g
            }
        }
    }
}

/// `mju_Halton`.
fn halton(index: usize, base: usize) -> f64 {
    let mut n0 = index;
    let b = base as f64;
    let mut f = 1.0 / b;
    let mut hn = 0.0;
    while n0 > 0 {
        let n1 = n0 / base;
        let r = n0 - n1 * base;
        hn += f * r as f64;
        f /= b;
        n0 = n1;
    }
    hn
}

/// `mapPose`: pose 1 seen from pose 2.
fn map_pose(pos1: V3, quat1: Q4, pos2: V3, quat2: Q4) -> (V3, M3) {
    let negquat = quat_neg(quat2);
    let negpos = scl(rot_vec_quat(pos2, negquat), -1.0);
    let mut q = quat_mul(negquat, quat1);
    quat_normalize(&mut q);
    let p = add(rot_vec_quat(pos1, negquat), negpos);
    (p, quat_to_mat(q))
}

/// `addPreContact`: a contact at `x` (in geom 2's frame) if it penetrates
/// and is new, its normal into the field.
fn add_contact(
    out: &mut Vec<SdfContact>,
    points: &mut Vec<V3>,
    x: V3,
    pos2: V3,
    quat2: Q4,
    dist: f64,
    s: &Sdf,
    flip: bool,
) {
    if dist > 0.0 || points.iter().any(|p| norm3(sub(x, *p)) < MINVAL) {
        return;
    }
    let mut n = s.gradient(x);
    if normalize(&mut n) < MINVAL {
        return;
    }
    points.push(x);
    // Into the field, or out of it for a flex (`flipNormal`).
    let n = if flip { n } else { scl(n, -1.0) };
    let normal = rot_vec_quat(n, quat2);
    let vec = scl(normal, -0.5 * dist);
    let pos = add(add(rot_vec_quat(x, quat2), pos2), vec);
    out.push(SdfContact { dist, pos, normal });
}

fn step_frank_wolfe(x: &mut V3, corners: &[V3; 3], iterations: usize, s: &Sdf) -> f64 {
    for step in 0..iterations {
        let grad = s.gradient(*x);
        let mut best = MAXVAL;
        let mut sv = [0.0; 3];
        for c in corners {
            let fun = c[0] * grad[0] + c[1] * grad[1] + c[2] * grad[2];
            if fun < best {
                best = fun;
                sv = *c;
            }
        }
        let sv = sub(sv, *x);
        let k = 2.0 / (step as f64 + 2.0);
        for i in 0..3 {
            x[i] += sv[i] * k;
        }
    }
    s.distance(*x)
}

fn step_gradient(x: &mut V3, s: &Sdf, niter: usize) -> f64 {
    let (c, rho, amin) = (0.1, 0.5, 1e-4);
    let mut dist = MAXVAL;
    for _ in 0..niter {
        let mut alpha = 2.0;
        let grad = s.gradient(*x);
        if grad
            .iter()
            .any(|g| g.is_nan() || *g > MAXVAL || *g < -MAXVAL)
        {
            return MAXVAL;
        }
        let x0 = *x;
        let dist0 = s.distance(x0);
        let mut wolfe = -c * alpha * (grad[0] * grad[0] + grad[1] * grad[1] + grad[2] * grad[2]);
        loop {
            alpha *= rho;
            wolfe *= rho;
            *x = [
                x0[0] + -alpha * grad[0],
                x0[1] + -alpha * grad[1],
                x0[2] + -alpha * grad[2],
            ];
            dist = s.distance(*x);
            if !(alpha > amin && dist - dist0 > wolfe) {
                break;
            }
        }
        if dist0 < dist {
            return dist;
        }
    }
    dist
}

/// `triangleIntersect`: whether a triangle may reach into the field, by
/// the sphere through it and a point pushed off its centroid.
fn triangle_intersect(t: &[V3; 3], s: &Sdf) -> bool {
    let e0 = sub(t[1], t[0]);
    let e1 = sub(t[2], t[0]);
    let mut normal = cross(e0, e1);
    normalize(&mut normal);
    let mut p = scl(t[0], 1.0 / 3.0);
    for k in 0..3 {
        p[k] += t[1][k] * (1.0 / 3.0);
    }
    for k in 0..3 {
        p[k] += t[2][k] * (1.0 / 3.0);
    }
    let dc = s.distance(p);
    let h = -dc / 10.0;
    if h.abs() < 0.1 {
        let a = norm3(sub(t[0], t[1]));
        let b = norm3(sub(t[1], t[2]));
        let c = norm3(sub(t[2], t[0]));
        let sp = (a + b + c) / 2.0;
        let area = (sp * (sp - a) * (sp - b) * (sp - c)).sqrt();
        let circ = (a * b * c) / (4.0 * area.max(MINVAL));
        return dc < circ;
    }
    for k in 0..3 {
        p[k] += normal[k] * -h;
    }
    let v = [sub(t[0], p), sub(t[1], p), sub(t[2], p)];
    let cr = [cross(v[1], v[2]), cross(v[2], v[0]), cross(v[0], v[1])];
    let d3 = |a: V3, b: V3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut center = scl(cr[0], d3(v[0], v[0]));
    for k in 0..3 {
        center[k] += cr[1][k] * d3(v[1], v[1]);
    }
    for k in 0..3 {
        center[k] += cr[2][k] * d3(v[2], v[2]);
    }
    let denom = 2.0 * d3(v[0], cr[0]);
    if denom.abs() < MINVAL {
        return dc < norm3(e0);
    }
    center = scl(center, 1.0 / denom);
    let r = d3(center, center).sqrt();
    center = add(center, p);
    s.distance(center) < r
}

fn box_intersect(bvh: &[f64; 6], offset: V3, rotation: &M3, s: &Sdf) -> bool {
    let r = norm3([bvh[3], bvh[4], bvh[5]]);
    let c = add(mat_vec(rotation, [bvh[0], bvh[1], bvh[2]]), offset);
    s.distance(c) < r
}

/// `mjc_MeshSDF`: each triangle of mesh `g1` near enough to `g2`'s field
/// descended from Halton points by Frank–Wolfe.
pub fn mesh_sdf(m: &Model, d: &Data, g1: usize, g2: usize) -> Vec<SdfContact> {
    let (pos1, pos2) = (d.geom_xpos[g1], d.geom_xpos[g2]);
    let quat1 = mat_to_quat(d.geom_xmat[g1]);
    let quat2 = mat_to_quat(d.geom_xmat[g2]);
    let (offset, rotation) = map_pose(pos1, quat1, pos2, quat2);
    let s = Sdf {
        m,
        geom: [g2, g2],
        ty: [GeomType::Sdf, GeomType::Sdf],
        relpos: [0.0; 3],
        relmat: [0.0; 9],
        kind: Kind::Single,
    };
    let Some(mesh) = m.geoms[g1].mesh.as_ref() else {
        return Vec::new();
    };
    let nstart = m.opt.sdf_initpoints.max(1);
    let mut cand: Vec<(V3, f64)> = Vec::new();
    let bvh = &mesh.bvh;
    if !bvh.aabb.is_empty() {
        let mut stack = vec![0usize];
        while let Some(node) = stack.pop() {
            let leaf = bvh.nodeid[node];
            if leaf != -1 {
                if box_intersect(&bvh.aabb[node], offset, &rotation, &s) {
                    let f = mesh.faces[leaf as usize];
                    let corners = f.map(|v| {
                        let p = mesh.vert[v].map(f64::from);
                        add(mat_vec(&rotation, p), offset)
                    });
                    if !triangle_intersect(&corners, &s) {
                        continue;
                    }
                    for sp in 0..nstart {
                        if cand.len() >= MAXCONPAIR {
                            break;
                        }
                        let mut u = halton(sp + 1, 2);
                        let mut v = halton(sp + 1, 3);
                        if u + v > 1.0 {
                            u = 1.0 - u;
                            v = 1.0 - v;
                        }
                        let b0 = 1.0 - u - v;
                        let mut x = [0.0; 3];
                        for k in 0..3 {
                            x[k] = b0 * corners[0][k] + u * corners[1][k] + v * corners[2][k];
                        }
                        let depth = step_frank_wolfe(&mut x, &corners, m.opt.sdf_iterations, &s);
                        if depth < 0.0 {
                            cand.push((x, depth));
                        }
                    }
                }
                continue;
            }
            if !box_intersect(&bvh.aabb[node], offset, &rotation, &s) {
                continue;
            }
            for c in bvh.child[node] {
                if c != -1 {
                    stack.push(c as usize);
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut points = Vec::new();
    for (x, dist) in cand {
        add_contact(&mut out, &mut points, x, pos2, quat2, dist, &s, false);
    }
    out
}

/// Triangle corners (in the field's frame) sampled from Halton points
/// and walked by Frank-Wolfe; the penetrating ones (`processSdfCorners`).
fn sdf_corners(corners: &[V3; 3], s: &Sdf, nstart: usize, cand: &mut Vec<(V3, f64)>) {
    if !triangle_intersect(corners, s) {
        return;
    }
    for sp in 0..nstart {
        if cand.len() >= MAXCONPAIR {
            break;
        }
        let mut u = halton(sp + 1, 2);
        let mut v = halton(sp + 1, 3);
        if u + v > 1.0 {
            u = 1.0 - u;
            v = 1.0 - v;
        }
        let b0 = 1.0 - u - v;
        let mut x = [0.0; 3];
        for k in 0..3 {
            x[k] = b0 * corners[0][k] + u * corners[1][k] + v * corners[2][k];
        }
        let depth = step_frank_wolfe(&mut x, corners, s.m.opt.sdf_iterations, s);
        if depth < 0.0 {
            cand.push((x, depth));
        }
    }
}

/// A cloth against an SDF geom (`mjc_FlexSDF`): down the flex's
/// hierarchy, each element's deepest sampled point; the contacts' normals
/// out of the field, each with its element.
pub fn flex_sdf(m: &Model, d: &Data, g: usize, fi: usize) -> Vec<(SdfContact, usize)> {
    let f = &m.flexes[fi];
    if f.dim != 2 || f.bvh.nodeid.is_empty() {
        return Vec::new();
    }
    let s = Sdf {
        m,
        geom: [g, g],
        ty: [GeomType::Sdf, GeomType::Sdf],
        relpos: [0.0; 3],
        relmat: [0.0; 9],
        kind: Kind::Single,
    };
    let sdf_pos = d.geom_xpos[g];
    let sdf_quat = mat_to_quat(d.geom_xmat[g]);
    let (offset, rotation) = map_pose([0.0; 3], [1.0, 0.0, 0.0, 0.0], sdf_pos, sdf_quat);
    let nstart = m.opt.sdf_initpoints.max(1);
    let x = &d.flexvert_xpos[fi];
    let bvh = &f.bvh;
    let aabb = &d.flex_bvh[fi];
    let mut cand: Vec<(V3, f64, usize)> = Vec::new();
    let mut stack = vec![0usize];
    while let Some(node) = stack.pop() {
        let leaf = bvh.nodeid[node];
        if leaf != -1 {
            if box_intersect(&aabb[node], offset, &rotation, &s) {
                let e = leaf as usize;
                let v = &f.elem[3 * e..3 * e + 3];
                let corners = [0, 1, 2].map(|k| add(mat_vec(&rotation, x[v[k]]), offset));
                let mut ec = Vec::new();
                sdf_corners(&corners, &s, nstart, &mut ec);
                if !ec.is_empty() {
                    let mut best = 0;
                    for i in 1..ec.len() {
                        if ec[i].1 < ec[best].1 {
                            best = i;
                        }
                    }
                    if cand.len() < MAXCONPAIR {
                        cand.push((ec[best].0, ec[best].1, e));
                    }
                }
            }
            continue;
        }
        if !box_intersect(&aabb[node], offset, &rotation, &s) {
            continue;
        }
        for c in bvh.child[node] {
            if c != -1 {
                stack.push(c as usize);
            }
        }
    }
    let mut out = Vec::new();
    let mut points = Vec::new();
    let mut res = Vec::new();
    for (p, dist, e) in cand {
        let before = out.len();
        add_contact(&mut out, &mut points, p, sdf_pos, sdf_quat, dist, &s, true);
        if out.len() > before {
            res.push((out[before], e));
        }
    }
    res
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
            let hs = h.size.map(super::model::f);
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

/// `mjc_SDF`: two fields — `g2` an `sdf` geom, `g1` a primitive or
/// another — sampled at Halton points of their boxes' overlap, each
/// descended on the combined field, projected onto the intersection, and
/// made a contact on the midsurface.
pub fn sdf_sdf(m: &Model, d: &Data, g1: usize, g2: usize) -> Vec<SdfContact> {
    let (pos1, pos2) = (d.geom_xpos[g1], d.geom_xpos[g2]);
    let size1 = geom_aabb(m, g1);
    let size2 = geom_aabb(m, g2);
    let quat1 = mat_to_quat(d.geom_xmat[g1]);
    let quat2 = mat_to_quat(d.geom_xmat[g2]);
    let (offset2, rotation2) = map_pose(pos1, quat1, pos1, quat1);
    let (offset21, rotation21) = map_pose(pos2, quat2, pos1, quat1);
    let (offset12, rotation12) = map_pose(pos1, quat1, pos2, quat2);
    let mut aabb1 = [MAXVAL, MAXVAL, MAXVAL, -MAXVAL, -MAXVAL, -MAXVAL];
    let mut aabb2 = aabb1;
    for i in 0..8 {
        let corner = |s: &[f64; 6]| {
            [
                if i & 1 != 0 { s[0] + s[3] } else { s[0] - s[3] },
                if i & 2 != 0 { s[1] + s[4] } else { s[1] - s[4] },
                if i & 4 != 0 { s[2] + s[5] } else { s[2] - s[5] },
            ]
        };
        let v1 = corner(&size1);
        let v2 = add(mat_vec(&rotation21, corner(&size2)), offset21);
        for k in 0..3 {
            aabb1[k] = aabb1[k].min(v1[k]);
            aabb1[3 + k] = aabb1[3 + k].max(v1[k]);
            aabb2[k] = aabb2[k].min(v2[k]);
            aabb2[3 + k] = aabb2[3 + k].max(v2[k]);
        }
    }
    let mut aabb = [0.0; 6];
    for k in 0..3 {
        aabb[k] = aabb1[k].max(aabb2[k]);
        aabb[3 + k] = aabb1[3 + k].min(aabb2[3 + k]);
    }
    if aabb[3] < aabb[0] || aabb[4] < aabb[1] || aabb[5] < aabb[2] {
        return Vec::new();
    }
    let mut s = Sdf {
        m,
        geom: [g2, g1],
        ty: [m.geoms[g2].ty, m.geoms[g1].ty],
        relpos: offset21,
        relmat: rotation21,
        kind: Kind::Collision,
    };
    let mut out = Vec::new();
    let mut points = Vec::new();
    for j in 0..m.opt.sdf_initpoints {
        let x = [
            aabb[0] + (aabb[3] - aabb[0]) * halton(j, 2),
            aabb[1] + (aabb[4] - aabb[1]) * halton(j, 3),
            aabb[2] + (aabb[5] - aabb[2]) * halton(j, 5),
        ];
        let y = add(mat_vec(&rotation2, x), offset2);
        let mut x = add(mat_vec(&rotation12, y), offset12);
        s.kind = Kind::Collision;
        step_gradient(&mut x, &s, m.opt.sdf_iterations);
        s.kind = Kind::Intersection;
        let dist = step_gradient(&mut x, &s, 1);
        s.kind = Kind::Midsurface;
        add_contact(&mut out, &mut points, x, pos2, quat2, dist, &s, false);
    }
    out
}
