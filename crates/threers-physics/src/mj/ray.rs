//! Rays against geoms (`engine_ray.c`): how far along, in lengths of the
//! ray's vector, the first surface is, and its normal there.

use super::math::*;
use super::model::*;
use super::Data;

/// `mjRAY_BOUNDEPS`.
const BOUNDEPS: f64 = 1e-12;

/// A distance and the normal there; `-1` and zeros for no hit.
pub type Hit = (f64, V3);

const MISS: Hit = (-1.0, [0.0; 3]);

/// `ray_map`: a ray in a geom's frame.
fn local(pos: V3, mat: &M3, p: V3, v: V3) -> (V3, V3) {
    (mat_t_vec(mat, sub(p, pos)), mat_t_vec(mat, v))
}

/// `ray_basis`: two axes across a ray.
fn basis(v: V3, v2: f64) -> (V3, V3) {
    let mut b0 = [1.0; 3];
    if v[0].abs() >= v[1].abs() && v[0].abs() >= v[2].abs() {
        b0[0] = 0.0;
    } else if v[1].abs() >= v[2].abs() {
        b0[1] = 0.0;
    } else {
        b0[2] = 0.0;
    }
    let mut b1 = add_scl(b0, v, -dot(v, b0) / v2);
    normalize(&mut b1);
    let mut b0 = cross(b1, v);
    normalize(&mut b0);
    (b0, b1)
}

/// `ray_quad`: both roots of `a·x² + 2·b·x + c`, and the first that is not
/// negative.
fn quad(a: f64, b: f64, c: f64) -> (f64, [f64; 2]) {
    let det = b * b - a * c;
    if det < 0.0 || a < MINVAL {
        return (-1.0, [-1.0; 2]);
    }
    let det = det.sqrt();
    let x = [(-b - det) / a, (-b + det) / a];
    let first = if x[0] >= 0.0 {
        x[0]
    } else if x[1] >= 0.0 {
        x[1]
    } else {
        -1.0
    };
    (first, x)
}

/// `ray_triangle`.
fn triangle(v: &[V3; 3], p: V3, dir: V3, b0: V3, b1: V3) -> Hit {
    let flat = v.map(|x| {
        let d = sub(x, p);
        [dot(b0, d), dot(b1, d)]
    });
    for k in 0..2 {
        if flat.iter().all(|f| f[k] > 0.0) || flat.iter().all(|f| f[k] < 0.0) {
            return MISS;
        }
    }
    let a = [
        flat[0][0] - flat[2][0],
        flat[1][0] - flat[2][0],
        flat[0][1] - flat[2][1],
        flat[1][1] - flat[2][1],
    ];
    let b = [-flat[2][0], -flat[2][1]];
    let det = a[0] * a[3] - a[1] * a[2];
    if det.abs() < MINVAL {
        return MISS;
    }
    let t0 = (a[3] * b[0] - a[1] * b[1]) / det;
    let t1 = (-a[2] * b[0] + a[0] * b[1]) / det;
    if t0 < 0.0 || t1 < 0.0 || t0 + t1 > 1.0 {
        return MISS;
    }
    let mut n = cross(sub(v[0], v[2]), sub(v[1], v[2]));
    let denom = dot(dir, n);
    if denom.abs() < MINVAL {
        return MISS;
    }
    let x = -dot(sub(p, v[2]), n) / denom;
    if x < 0.0 {
        return MISS;
    }
    normalize(&mut n);
    (x, n)
}

fn plane(pos: V3, mat: &M3, size: V3, p: V3, v: V3) -> Hit {
    let (lp, lv) = local(pos, mat, p, v);
    if lv[2] > -MINVAL {
        return MISS;
    }
    let x = -lp[2] / lv[2];
    if x < 0.0 {
        return MISS;
    }
    let p0 = lp[0] + x * lv[0];
    let p1 = lp[1] + x * lv[1];
    if (size[0] <= 0.0 || p0.abs() <= size[0]) && (size[1] <= 0.0 || p1.abs() <= size[1]) {
        (x, [mat[2], mat[5], mat[8]])
    } else {
        MISS
    }
}

fn sphere(pos: V3, dist_sqr: f64, p: V3, v: V3) -> Hit {
    let dif = sub(p, pos);
    let (x, _) = quad(dot(v, v), dot(v, dif), dot(dif, dif) - dist_sqr);
    if x < 0.0 {
        return MISS;
    }
    let mut n = sub(add_scl(p, v, x), pos);
    normalize(&mut n);
    (x, n)
}

fn capsule(pos: V3, mat: &M3, size: V3, p: V3, v: V3) -> Hit {
    let ssz = size[0] + size[1];
    if sphere(pos, ssz * ssz, p, v).0 < 0.0 {
        return MISS;
    }
    let (lp, lv) = local(pos, mat, p, v);
    let mut x = -1.0;
    // Which part: the bottom cap, the side or the top cap.
    let mut part = 0.0;
    let a = lv[0] * lv[0] + lv[1] * lv[1];
    let b = lv[0] * lp[0] + lv[1] * lp[1];
    let c = lp[0] * lp[0] + lp[1] * lp[1] - size[0] * size[0];
    let (sol, _) = quad(a, b, c);
    if sol >= 0.0 && (lp[2] + sol * lv[2]).abs() <= size[1] {
        x = sol;
    }
    for end in [1.0, -1.0] {
        let q = [
            lp[0],
            lp[1],
            if end > 0.0 {
                lp[2] - size[1]
            } else {
                lp[2] + size[1]
            },
        ];
        let (_, xx) = quad(dot(lv, lv), dot(lv, q), dot(q, q) - size[0] * size[0]);
        for t in xx {
            let z = lp[2] + t * lv[2];
            let beyond = if end > 0.0 {
                z >= size[1]
            } else {
                z <= -size[1]
            };
            if t >= 0.0 && beyond && (x < 0.0 || t < x) {
                x = t;
                part = end;
            }
        }
    }
    if x < 0.0 {
        return MISS;
    }
    let z = if part == 0.0 {
        0.0
    } else {
        lp[2] + lv[2] * x - size[1] * part
    };
    let mut n = [lp[0] + lv[0] * x, lp[1] + lv[1] * x, z];
    normalize(&mut n);
    (x, mat_vec(mat, n))
}

fn ellipsoid(pos: V3, mat: &M3, size: V3, p: V3, v: V3) -> Hit {
    let (lp, lv) = local(pos, mat, p, v);
    let s = size.map(|x| 1.0 / (x * x));
    let a = s[0] * lv[0] * lv[0] + s[1] * lv[1] * lv[1] + s[2] * lv[2] * lv[2];
    let b = s[0] * lv[0] * lp[0] + s[1] * lv[1] * lp[1] + s[2] * lv[2] * lp[2];
    let c = s[0] * lp[0] * lp[0] + s[1] * lp[1] * lp[1] + s[2] * lp[2] * lp[2] - 1.0;
    let (x, _) = quad(a, b, c);
    if x < 0.0 {
        return MISS;
    }
    let l = add_scl(lp, lv, x);
    let mut n = [s[0] * l[0], s[1] * l[1], s[2] * l[2]];
    normalize(&mut n);
    (x, mat_vec(mat, n))
}

fn cylinder(pos: V3, mat: &M3, size: V3, p: V3, v: V3) -> Hit {
    if sphere(pos, size[0] * size[0] + size[1] * size[1], p, v).0 < 0.0 {
        return MISS;
    }
    let (lp, lv) = local(pos, mat, p, v);
    let mut x = -1.0;
    let mut part = 0.0;
    if lv[2].abs() > MINVAL {
        for side in [-1.0, 1.0] {
            let sol = (side * size[1] - lp[2]) / lv[2];
            if sol >= 0.0 {
                let p0 = lp[0] + sol * lv[0];
                let p1 = lp[1] + sol * lv[1];
                if p0 * p0 + p1 * p1 <= size[0] * size[0] && (x < 0.0 || sol < x) {
                    x = sol;
                    part = side;
                }
            }
        }
    }
    let a = lv[0] * lv[0] + lv[1] * lv[1];
    let b = lv[0] * lp[0] + lv[1] * lp[1];
    let c = lp[0] * lp[0] + lp[1] * lp[1] - size[0] * size[0];
    let (sol, _) = quad(a, b, c);
    if sol >= 0.0 && (lp[2] + sol * lv[2]).abs() <= size[1] && (x < 0.0 || sol < x) {
        x = sol;
        part = 0.0;
    }
    if x < 0.0 {
        return MISS;
    }
    let n = if part == 0.0 {
        let mut n = [lp[0] + lv[0] * x, lp[1] + lv[1] * x, 0.0];
        normalize(&mut n);
        n
    } else {
        [0.0, 0.0, part]
    };
    (x, mat_vec(mat, n))
}

/// `ray_box`, and where the ray meets each face (`-1`: nowhere).
fn cuboid(pos: V3, mat: &M3, size: V3, p: V3, v: V3) -> (Hit, [f64; 6]) {
    let mut all = [-1.0; 6];
    let ssz = size[0] * size[0] + size[1] * size[1] + size[2] * size[2];
    if sphere(pos, ssz, p, v).0 < 0.0 {
        return (MISS, all);
    }
    let (lp, lv) = local(pos, mat, p, v);
    let mut x = -1.0;
    let mut n = [0.0; 3];
    for i in 0..3 {
        if lv[i].abs() <= MINVAL {
            continue;
        }
        let [j, k] = [[1, 2], [0, 2], [0, 1]][i];
        for (s, side) in [-1.0, 1.0].into_iter().enumerate() {
            let sol = (side * size[i] - lp[i]) / lv[i];
            if sol >= 0.0
                && (lp[j] + sol * lv[j]).abs() <= size[j]
                && (lp[k] + sol * lv[k]).abs() <= size[k]
            {
                if x < 0.0 || sol < x {
                    x = sol;
                    n = [0.0; 3];
                    n[i] = side;
                }
                all[2 * i + s] = sol;
            }
        }
    }
    if x < 0.0 {
        (MISS, all)
    } else {
        ((x, mat_vec(mat, n)), all)
    }
}

/// A ray across a height field's cells (`mjRayHfield`).
struct Cells<'a> {
    data: &'a [f32],
    ncol: usize,
    size: [f64; 4],
    d: [f64; 2],
    inv: [f64; 2],
    lp: V3,
    lv: V3,
    b0: V3,
    b1: V3,
    pad: f64,
}

impl Cells<'_> {
    /// `ray_hfieldCell`: a cell's two triangles.
    fn cell(&self, r: usize, c: usize, zmin: f64, zmax: f64, best: &mut Hit) {
        let (n, s) = (self.ncol, self.size);
        let at = |r: usize, c: usize| self.data[r * n + c];
        let z = [at(r, c), at(r, c + 1), at(r + 1, c), at(r + 1, c + 1)];
        let lo = z.iter().fold(z[0], |a, b| if *b < a { *b } else { a });
        let hi = z.iter().fold(z[0], |a, b| if *b > a { *b } else { a });
        if zmin > hi as f64 * s[2] || zmax < lo as f64 * s[2] {
            return;
        }
        let x0 = self.d[0] * c as f64 - s[0];
        let x1 = self.d[0] * (c + 1) as f64 - s[0];
        let y0 = self.d[1] * r as f64 - s[1];
        let y1 = self.d[1] * (r + 1) as f64 - s[1];
        let [z00, z01, z10, z11] = z.map(|z| z as f64 * s[2]);
        for v in [
            [[x0, y0, z00], [x1, y0, z01], [x1, y1, z11]],
            [[x0, y0, z00], [x1, y1, z11], [x0, y1, z10]],
        ] {
            let hit = triangle(&v, self.lp, self.lv, self.b0, self.b1);
            if hit.0 >= 0.0 && (best.0 < 0.0 || hit.0 < best.0) {
                *best = hit;
            }
        }
    }

    /// `ray_hfieldSweep`: the cells in the ray's order along `major`.
    fn sweep(
        &self,
        major: usize,
        lo: [usize; 2],
        hi: [usize; 2],
        start: f64,
        bound: f64,
        best: &mut Hit,
    ) {
        let minor = 1 - major;
        let (dmaj, smaj, smin, pad) = (self.d[major], self.size[major], self.size[minor], self.pad);
        let inv = 1.0 / self.lv[major];
        let up = self.lv[major] > 0.0;
        let mut k = if up { lo[major] } else { hi[major] };
        loop {
            let (a, b) = (
                dmaj * k as f64 - smaj - pad,
                dmaj * (k + 1) as f64 - smaj + pad,
            );
            let (p_lo, p_hi) = if up { (a, b) } else { (b, a) };
            let mut t_lo = (p_lo - self.lp[major]) * inv;
            let mut t_hi = (p_hi - self.lp[major]) * inv;
            if t_lo < start {
                t_lo = start;
            }
            if t_hi > bound {
                t_hi = bound;
            }
            if t_lo > bound || (best.0 >= 0.0 && t_lo > best.0) {
                break;
            }
            if t_lo <= t_hi {
                let ua = self.lp[minor] + t_lo * self.lv[minor];
                let ub = self.lp[minor] + t_hi * self.lv[minor];
                let j_lo = clamp_floor(
                    (ua.min(ub) - pad + smin) * self.inv[minor],
                    lo[minor],
                    hi[minor],
                );
                let j_hi = clamp_floor(
                    (ua.max(ub) + pad + smin) * self.inv[minor],
                    lo[minor],
                    hi[minor],
                );
                let za = self.lp[2] + t_lo * self.lv[2];
                let zb = self.lp[2] + t_hi * self.lv[2];
                for j in j_lo..=j_hi {
                    let (r, c) = if major == 0 { (j, k) } else { (k, j) };
                    self.cell(r, c, za.min(zb) - pad, za.max(zb) + pad, best);
                }
            }
            if k == if up { hi[major] } else { lo[major] } {
                break;
            }
            k = if up { k + 1 } else { k - 1 };
        }
    }
}

/// `ray_clampFloor`.
fn clamp_floor(u: f64, lo: usize, hi: usize) -> usize {
    if !(u > lo as f64) {
        lo
    } else if u >= hi as f64 {
        hi
    } else {
        u.floor() as usize
    }
}

/// `ray_slabRange`.
fn slab(lp: V3, lv: V3, lo: V3, hi: V3) -> Option<(f64, f64)> {
    let (mut tmin, mut tmax) = (0.0, f64::INFINITY);
    for i in 0..3 {
        if lv[i] == 0.0 {
            if lp[i] < lo[i] || lp[i] > hi[i] {
                return None;
            }
            continue;
        }
        let (mut t1, mut t2) = ((lo[i] - lp[i]) / lv[i], (hi[i] - lp[i]) / lv[i]);
        if t1 > t2 {
            (t1, t2) = (t2, t1);
        }
        if t1 > tmin {
            tmin = t1;
        }
        if t2 < tmax {
            tmax = t2;
        }
    }
    (tmax.is_finite() && tmin <= tmax).then_some((tmin, tmax))
}

/// `mj_rayHfield`.
fn height_field(m: &Model, d: &Data, g: usize, p: V3, v: V3) -> Hit {
    let Some(hf) = m.geoms[g].hfield.as_deref() else {
        return MISS;
    };
    let (nrow, ncol, data) = (hf.nrow, hf.ncol, &hf.elevation[..]);
    let size = hf.sizes();
    let (pos, mat) = (d.geom_xpos[g], &d.geom_xmat[g]);
    let up = [mat[2], mat[5], mat[8]];
    let base = [size[0], size[1], size[3] / 2.0];
    let base_pos = [0, 1, 2].map(|k| pos[k] - up[k] * base[2]);
    let top = [size[0], size[1], size[2] / 2.0];
    let top_pos = [0, 1, 2].map(|k| pos[k] + up[k] * top[2]);
    let (hit, all) = cuboid(top_pos, mat, top, p, v);
    if hit.0 < 0.0 || nrow < 2 || ncol < 2 {
        return cuboid(base_pos, mat, base, p, v).0;
    }
    let (lp, lv) = local(pos, mat, p, v);
    let (tmin, tmax) = slab(
        lp,
        lv,
        [-size[0], -size[1], 0.0],
        [size[0], size[1], size[2]],
    )
    .unwrap_or_else(|| {
        let inside =
            lp[0].abs() <= size[0] && lp[1].abs() <= size[1] && lp[2] >= 0.0 && lp[2] <= size[2];
        let last = all.iter().fold(hit.0, |a, b| if *b > a { *b } else { a });
        (if inside { 0.0 } else { hit.0 }, last)
    });
    // What keeps the cells' bounds watertight.
    let scale = lp[0].abs()
        + lp[1].abs()
        + lp[2].abs()
        + tmax * (lv[0].abs() + lv[1].abs() + lv[2].abs())
        + size[0]
        + size[1]
        + size[2];
    let pad = 1e-11 * scale;
    let (start, end) = slab(
        lp,
        lv,
        [-size[0] - pad, -size[1] - pad, -pad],
        [size[0] + pad, size[1] + pad, size[2] + pad],
    )
    .unwrap_or((tmin, tmax));
    let on_base = || {
        let (x, n) = cuboid(base_pos, mat, base, p, v).0;
        (x, mat_t_vec(mat, n))
    };
    let mut best = MISS;
    let checked = lp[2] <= pad;
    if checked {
        best = on_base();
    }
    let (nc, nr) = (ncol - 1, nrow - 1);
    let (dx, dy) = (2.0 * size[0] / nc as f64, 2.0 * size[1] / nr as f64);
    let (inv_dx, inv_dy) = (1.0 / dx, 1.0 / dy);
    // The sides, under the surface's edges.
    let mut side: Option<(f64, usize)> = None;
    for (i, &t) in all[..4].iter().enumerate() {
        if t >= 0.0 && (best.0 < 0.0 || t < best.0) && side.is_none_or(|s| t < s.0) {
            let z = (lp[2] + t * lv[2]) / size[2];
            let (y, y0, z0, z1) = if i < 2 {
                let y = (lp[1] + t * lv[1] + size[1]) / dy;
                let y0 = y.floor().min(nrow as f64 - 2.0).max(0.0);
                let at = |r: usize| data[r * ncol + if i == 1 { ncol - 1 } else { 0 }] as f64;
                (y, y0, at(y0 as usize), at(y0 as usize + 1))
            } else {
                let y = (lp[0] + t * lv[0] + size[0]) / dx;
                let y0 = y.floor().min(ncol as f64 - 2.0).max(0.0);
                let at = |c: usize| data[c + if i == 3 { (nrow - 1) * ncol } else { 0 }] as f64;
                (y, y0, at(y0 as usize), at(y0 as usize + 1))
            };
            if z < z0 * (y0 + 1.0 - y) + z1 * (y - y0) {
                side = Some((t, i));
            }
        }
    }
    let mut bound = end;
    if best.0 >= 0.0 && best.0 < bound {
        bound = best.0;
    }
    if let Some((t, _)) = side
        && t < bound
    {
        bound = t;
    }
    if start <= bound {
        let (b0, b1) = basis(lv, dot(lv, lv));
        let range = |k: usize, inv: f64, n: usize| {
            let (a, b) = (lp[k] + start * lv[k], lp[k] + bound * lv[k]);
            (
                clamp_floor((a.min(b) - pad + size[k]) * inv, 0, n - 1),
                clamp_floor((a.max(b) + pad + size[k]) * inv, 0, n - 1),
            )
        };
        let (cmin, cmax) = range(0, inv_dx, nc);
        let (rmin, rmax) = range(1, inv_dy, nr);
        let cells = Cells {
            data,
            ncol,
            size,
            d: [dx, dy],
            inv: [inv_dx, inv_dy],
            lp,
            lv,
            b0,
            b1,
            pad,
        };
        let (lo, hi) = ([cmin, rmin], [cmax, rmax]);
        let (adx, ady) = (lv[0].abs() * inv_dx, lv[1].abs() * inv_dy);
        let many = (cmax - cmin > 1 || rmax - rmin > 1) && (lv[0] != 0.0 || lv[1] != 0.0);
        if many && adx >= ady && (1.0 / lv[0]).is_finite() {
            cells.sweep(0, lo, hi, start, bound, &mut best);
        } else if many && lv[1] != 0.0 && (1.0 / lv[1]).is_finite() {
            cells.sweep(1, lo, hi, start, bound, &mut best);
        } else {
            let za = lp[2] + start * lv[2];
            let zb = lp[2] + bound * lv[2];
            for r in rmin..=rmax {
                for c in cmin..=cmax {
                    cells.cell(r, c, za.min(zb) - pad, za.max(zb) + pad, &mut best);
                }
            }
        }
    }
    if !checked && lv[2] < 0.0 && (best.0 < 0.0 || lp[2] + best.0 * lv[2] <= pad) {
        let hit = on_base();
        if hit.0 >= 0.0 && (best.0 < 0.0 || hit.0 <= best.0) {
            best = hit;
        }
    }
    if let Some((t, i)) = side
        && (best.0 < 0.0 || t < best.0)
    {
        let mut n = [0.0; 3];
        n[i / 2] = if i % 2 == 0 { -1.0 } else { 1.0 };
        best = (t, n);
    }
    if best.0 < 0.0 {
        MISS
    } else {
        (best.0, mat_vec(mat, best.1))
    }
}

/// `ray_meshTree`: down the mesh's hierarchy, the nearer child first.
fn mesh(mesh: &super::mesh::MeshData, pos: V3, mat: &M3, p: V3, v: V3) -> Hit {
    const FEPS: f64 = 4.0 * f32::EPSILON as f64;
    const DEPS: f64 = 4.0 * f64::EPSILON;
    let bvh = &mesh.bvh;
    if bvh.aabb.is_empty() {
        return MISS;
    }
    let (lp, lv) = local(pos, mat, p, v);
    let inv = lv.map(|x| 1.0 / x);
    let neg = inv.map(|x| x < 0.0);
    let (mut near, mut far) = ([0.0; 3], [0.0; 3]);
    for k in 0..3 {
        let root = &bvh.aabb[0];
        let pad =
            FEPS * (root[k].abs() + root[3 + k]) + DEPS * lp[k].abs() + f32::MIN_POSITIVE as f64;
        near[k] = if neg[k] { lp[k] - pad } else { lp[k] + pad };
        far[k] = if neg[k] { lp[k] + pad } else { lp[k] - pad };
    }
    // `raySlabDist`.
    let enter = |n: usize, max: f64| -> Option<f64> {
        let a = &bvh.aabb[n];
        let (mut tmin, mut tmax) = (0.0, max);
        for k in 0..3 {
            let (lo, hi) = (a[k] - a[3 + k], a[k] + a[3 + k]);
            let (first, last) = if neg[k] { (hi, lo) } else { (lo, hi) };
            let t0 = (first - near[k]) * inv[k];
            let t1 = (last - far[k]) * inv[k];
            tmin = if t0 > tmin { t0 } else { tmin };
            tmax = if t1 < tmax { t1 } else { tmax };
        }
        (tmin <= tmax && tmin < f64::INFINITY).then_some(tmin)
    };
    let mut max = f64::INFINITY;
    let Some(t) = enter(0, max) else {
        return MISS;
    };
    let v2 = dot(lv, lv);
    if !(v2 >= MINVAL * MINVAL && v2 < f64::INFINITY) || lp.iter().any(|x| !x.is_finite()) {
        return MISS;
    }
    let (b0, b1) = basis(lv, v2);
    let mut best = MISS;
    let mut stack = vec![(0usize, t)];
    while let Some((n, t)) = stack.pop() {
        if !(t <= max) {
            continue;
        }
        if bvh.nodeid[n] != -1 {
            let face = mesh.faces[bvh.nodeid[n] as usize];
            let hit = triangle(&face.map(|i| mesh.vert[i].map(f64::from)), lp, lv, b0, b1);
            if hit.0 >= 0.0 && (best.0 < 0.0 || hit.0 < best.0) {
                best = hit;
                max = hit.0 * (1.0 + 1e-11) + MINVAL;
            }
            continue;
        }
        let [c0, c1] = bvh.child[n].map(|c| {
            (c != -1)
                .then(|| enter(c as usize, max).map(|t| (c as usize, t)))
                .flatten()
        });
        match (c0, c1) {
            (Some(a), Some(b)) if a.1 <= b.1 => stack.extend([b, a]),
            (Some(a), Some(b)) => stack.extend([a, b]),
            (a, b) => stack.extend(a.or(b)),
        }
    }
    if best.0 < 0.0 {
        MISS
    } else {
        (best.0, mat_vec(mat, best.1))
    }
}

/// `ray_sdf`: marched along the distance field.
fn sdf(m: &Model, d: &Data, g: usize, p: V3, v: V3) -> Hit {
    let (pos, mat) = (d.geom_xpos[g], &d.geom_xmat[g]);
    if cuboid(pos, mat, m.geoms[g].size, p, v).0 .0 < 0.0 {
        return MISS;
    }
    let (lp, mut lv) = local(pos, mat, p, v);
    let len = normalize(&mut lv);
    if len < MINVAL {
        return MISS;
    }
    let mut total = 0.0;
    for _ in 0..40 {
        let Some(x) = super::sdf::distance(m, g, add_scl(lp, lv, total)) else {
            return MISS;
        };
        let x = x.abs();
        total += x;
        if x < 1e-7 {
            let mut n = super::sdf::gradient(m, g, add_scl(lp, lv, total));
            normalize(&mut n);
            return (total / len, mat_vec(mat, n));
        }
        if x > 1000000.0 {
            break;
        }
    }
    MISS
}

/// A ray from `p` along `v` against a primitive (`mju_rayGeom`).
pub fn primitive(ty: GeomType, pos: V3, mat: &M3, size: V3, p: V3, v: V3) -> Hit {
    match ty {
        GeomType::Plane => plane(pos, mat, size, p, v),
        GeomType::Sphere => sphere(pos, size[0] * size[0], p, v),
        GeomType::Capsule => capsule(pos, mat, size, p, v),
        GeomType::Ellipsoid => ellipsoid(pos, mat, size, p, v),
        GeomType::Cylinder => cylinder(pos, mat, size, p, v),
        GeomType::Box => cuboid(pos, mat, size, p, v).0,
        _ => MISS,
    }
}

/// `mj_raySiteMesh`: a ray against a mesh site, the site's frame composed
/// with the mesh's.
pub fn site_mesh(m: &Model, d: &Data, s: usize, p: V3, v: V3) -> Hit {
    let Some(x) = m.sites[s].mesh.as_deref() else {
        return MISS;
    };
    let mat = mat_mul(&d.site_xmat[s], &quat_to_mat(x.quat));
    let pos = add(mat_vec(&d.site_xmat[s], x.pos), d.site_xpos[s]);
    mesh(x, pos, &mat, p, v)
}

/// A ray against geom `g` (`ray_geom`).
pub fn geom(m: &Model, d: &Data, g: usize, p: V3, v: V3) -> Hit {
    let x = &m.geoms[g];
    match x.ty {
        GeomType::Mesh => x
            .mesh
            .as_deref()
            .map_or(MISS, |x| mesh(x, d.geom_xpos[g], &d.geom_xmat[g], p, v)),
        GeomType::HField => height_field(m, d, g, p, v),
        GeomType::Sdf => sdf(m, d, g, p, v),
        ty => primitive(ty, d.geom_xpos[g], &d.geom_xmat[g], x.size, p, v),
    }
}

/// What of a flex a ray may hit (`mj_rayFlex`'s flags): its vertices,
/// edges and faces as drawn, or its skin; and which layer of a solid's
/// faces.
#[derive(Debug, Clone, Copy, Default)]
pub struct FlexParts {
    pub vert: bool,
    pub edge: bool,
    pub face: bool,
    pub skin: bool,
    pub layer: usize,
}

/// `mj_rayFlex`: a ray from `p` along `v` against flex `fi` — vertices as
/// spheres and edges as capsules of the flex's radius, faces as triangles —
/// the distance, the normal there and the nearest vertex.
pub fn flex(
    m: &Model,
    d: &Data,
    fi: usize,
    parts: FlexParts,
    p: V3,
    v: V3,
) -> (f64, V3, Option<usize>) {
    let f = &m.flexes[fi];
    let dim = f.dim;
    let x = &d.flexvert_xpos[fi];
    let miss = (-1.0, [0.0; 3], None);
    // The bounding box, grown by the radius.
    let mut bx = [[0.0; 2]; 3];
    for (i, pv) in x.iter().enumerate() {
        for j in 0..3 {
            if bx[j][0] > pv[j] || i == 0 {
                bx[j][0] = pv[j];
            }
            if bx[j][1] < pv[j] || i == 0 {
                bx[j][1] = pv[j];
            }
        }
    }
    let radius = f.radius;
    for b in bx.iter_mut() {
        b[0] -= radius;
        b[1] += radius;
    }
    let pos = bx.map(|b| (b[0] + b[1]) / 2.0);
    let size = bx.map(|b| (b[1] - b[0]) / 2.0);
    const IDENT: M3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    if cuboid(pos, &IDENT, size, p, v).0 .0 < 0.0 {
        return miss;
    }
    let (b0, b1) = basis(v, dot(v, v));
    let (mut best, mut normal, mut vertid) = (-1.0, [0.0; 3], None);
    let dist = |a: V3, b: V3| norm(sub(a, b));
    if (parts.edge || (dim > 1 && parts.skin)) && !f.edges.is_empty() {
        for &[a, b] in &f.edges {
            let (v1, v2) = (x[a], x[b]);
            let mid = scl(add(v1, v2), 0.5);
            let mut dif = sub(v2, v1);
            let half = normalize(&mut dif) / 2.0;
            let mat = quat_to_mat(quat_z2vec(dif));
            let (sol, n) = capsule(mid, &mat, [radius, half, 0.0], p, v);
            if sol >= 0.0 && (best < 0.0 || sol < best) {
                best = sol;
                normal = n;
                let at = add_scl(p, v, sol);
                vertid = Some(if dist(v1, at) < dist(v2, at) { a } else { b });
            }
        }
    } else if (parts.vert || (dim == 0 && parts.skin)) && !(dim > 1 && parts.skin) {
        for (i, &c) in x.iter().enumerate() {
            let (sol, n) = sphere(c, radius * radius, p, v);
            if sol >= 0.0 && (best < 0.0 || sol < best) {
                best = sol;
                normal = n;
                vertid = Some(i);
            }
        }
    }
    if dim > 1 && (parts.face || parts.skin) {
        for e in 0..f.elem.len() / (dim + 1) {
            let layer = f.elemlayer.get(e).copied().unwrap_or(0);
            if dim == 3 && ((parts.skin && layer > 0) || (!parts.skin && layer != parts.layer)) {
                continue;
            }
            let ed = &f.elem[e * (dim + 1)..(e + 1) * (dim + 1)];
            const VID: [[usize; 3]; 4] = [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]];
            for vid in &VID[..if dim == 2 { 1 } else { 4 }] {
                let tri = vid.map(|k| x[ed[k]]);
                let (sol, n) = triangle(&tri, p, v, b0, b1);
                if sol >= 0.0 && (best < 0.0 || sol < best) {
                    best = sol;
                    normal = n;
                    let at = add_scl(p, v, sol);
                    let dd = tri.map(|c| dist(c, at));
                    vertid = Some(if dd[0] <= dd[1] && dd[0] <= dd[2] {
                        ed[vid[0]]
                    } else if dd[1] <= dd[2] {
                        ed[vid[1]]
                    } else {
                        ed[vid[2]]
                    });
                }
            }
        }
    }
    (best, normal, vertid)
}

/// `ray_cull`: whether a geom's bounding sphere rules it out.
fn cull(m: &Model, d: &Data, g: usize, p: V3, dir: V3, len: f64, dist: f64) -> bool {
    let r = m.geoms[g].rbound;
    if r <= 0.0 || m.geoms[g].ty == GeomType::Sdf {
        return false;
    }
    let dif = sub(d.geom_xpos[g], p);
    let proj = dot(dif, dir);
    let pad = r + BOUNDEPS * (proj.abs() + r);
    if proj + pad < 0.0 || (dist >= 0.0 && proj - pad > dist * len) {
        return true;
    }
    let perp = add_scl(dif, dir, -proj);
    dot(perp, perp) > pad * pad
}

/// The nearest geom along a ray that shows and is not body `exclude`'s
/// (`mj_ray`), with its normal; geoms wholly past `cutoff` are left out
/// (`mj_multiRay`).
pub fn nearest(
    m: &Model,
    d: &Data,
    p: V3,
    v: V3,
    exclude: usize,
    cutoff: f64,
) -> (Option<usize>, Hit) {
    let len = norm(v);
    let mut best = (None, MISS);
    if !(len >= MINVAL) {
        return best;
    }
    let by = 1.0 / len;
    let dir = v.map(|x| x * by);
    for (g, x) in m.geoms.iter().enumerate() {
        if x.body == exclude || x.invisible || cull(m, d, g, p, dir, len, best.1 .0) {
            continue;
        }
        if x.rbound > 0.0
            && x.ty != GeomType::Sdf
            && norm(sub(d.geom_xpos[g], p)) > cutoff + x.rbound
        {
            continue;
        }
        let hit = geom(m, d, g, p, v);
        if hit.0 >= 0.0 && (hit.0 < best.1 .0 || best.1 .0 < 0.0) {
            best = (Some(g), hit);
        }
    }
    best
}
