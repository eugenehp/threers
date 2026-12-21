//! Stable neo-Hookean tetrahedra (Smith et al., Stable Neo-Hookean Flesh
//! Simulation): the cubic and volume terms their stiffness records add to
//! the quadratic edge energy, and the material's Hessian projected to be
//! positive semidefinite in the frame of the deformation's signed singular
//! values.

use super::flex::stretch_tension;
use super::math::*;

const EDGES: [[usize; 2]; 6] = [[0, 1], [1, 2], [2, 0], [2, 3], [0, 3], [1, 3]];

/// `mj_snhCubic`: twice the gradient of `gamma·P(s)`, `P` the determinant of
/// the Gram matrix's difference, added to the edges' tension.
pub fn cubic(tension: &mut [f64; 6], s: &[f64; 6], gamma: f64) {
    let (a, b, c) = (s[0], s[2], s[4]);
    let d = (s[0] + s[2] - s[1]) / 2.0;
    let e = (s[0] + s[4] - s[5]) / 2.0;
    let f = (s[2] + s[4] - s[3]) / 2.0;
    let cof = [
        b * c - f * f,
        a * c - e * e,
        a * b - d * d,
        e * f - c * d,
        d * f - b * e,
        d * e - a * f,
    ];
    let g = [
        cof[0] + cof[3] + cof[4],
        -cof[3],
        cof[1] + cof[3] + cof[5],
        -cof[5],
        cof[2] + cof[4] + cof[5],
        -cof[4],
    ];
    for i in 0..6 {
        tension[i] += g[i] * (2.0 * gamma);
    }
}

/// `mj_snhVolume`: the signed volume ratio and its gradients by the four
/// vertices.
pub fn volume(edgevec: &[V3; 6], k: &[f64]) -> (f64, [V3; 4]) {
    let a = edgevec[0].map(|x| -x);
    let b = edgevec[2];
    let c = edgevec[4].map(|x| -x);
    let mut grad = [[0.0; 3], cross(b, c), cross(c, a), cross(a, b)];
    let j = k[23] * dot(a, grad[1]);
    for x in 0..3 {
        for v in 1..4 {
            grad[v][x] *= k[23];
            grad[0][x] -= grad[v][x];
        }
    }
    (j, grad)
}

/// The eigenvalues and eigenvectors (columns) of a symmetric matrix, without
/// iterating (`snhEigen3`): the isolated root of its cubic, then the 2×2
/// problem left over.
fn eigen3(a: &M3) -> (V3, M3) {
    let scale = a.iter().fold(0.0, |s: f64, x| s.max(x.abs()));
    let mut q9 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    if scale == 0.0 {
        return ([0.0; 3], q9);
    }
    let d = a.map(|x| x / scale);
    if d[1] == 0.0 && d[2] == 0.0 && d[5] == 0.0 {
        return ([a[0], a[4], a[8]], q9);
    }
    // Less its mean trace, and scaled.
    let mean = (d[0] + d[4] + d[8]) / 3.0;
    let mut b = d;
    for i in 0..3 {
        b[4 * i] -= mean;
    }
    let bscale = b.iter().fold(0.0, |s: f64, x| s.max(x.abs()));
    b = b.map(|x| x / bscale);
    let p = ((b[0] * b[0]
        + b[4] * b[4]
        + b[8] * b[8]
        + 2.0 * (b[1] * b[1] + b[2] * b[2] + b[5] * b[5]))
        / 6.0)
        .sqrt();
    b = b.map(|x| x / p);
    let determinant = b[0] * (b[4] * b[8] - b[5] * b[5]) - b[1] * (b[1] * b[8] - b[2] * b[5])
        + b[2] * (b[1] * b[5] - b[2] * b[4]);
    let r = determinant / 2.0;
    let mut root = 2.0 * (f64::min(1.0, r.abs()).acos() / 3.0).cos();
    if r < 0.0 {
        root = -root;
    }
    for i in 0..3 {
        b[4 * i] -= root;
    }
    // The rows left are perpendicular to its eigenvector: their longest
    // cross product.
    let rows = [[b[0], b[1], b[2]], [b[3], b[4], b[5]], [b[6], b[7], b[8]]];
    let crosses = [
        cross(rows[0], rows[1]),
        cross(rows[0], rows[2]),
        cross(rows[1], rows[2]),
    ];
    let mut nrm = [0.0; 3];
    let mut best = 0;
    for i in 0..3 {
        nrm[i] = dot(crosses[i], crosses[i]);
        if nrm[i] > nrm[best] {
            best = i;
        }
    }
    let q = scl(crosses[best], 1.0 / nrm[best].sqrt());
    let u = if q[0].abs() > q[1].abs() {
        let inv = 1.0 / (q[0] * q[0] + q[2] * q[2]).sqrt();
        [-q[2] * inv, 0.0, q[0] * inv]
    } else {
        let inv = 1.0 / (q[1] * q[1] + q[2] * q[2]).sqrt();
        [0.0, q[2] * inv, -q[1] * inv]
    };
    let v = cross(q, u);
    let (du, dv, dq) = (mat_vec(&d, u), mat_vec(&d, v), mat_vec(&d, q));
    let (a2, b2, c2) = (dot(u, du), dot(u, dv), dot(v, dv));
    let (mut cosine, mut sine, mut t) = (1.0, 0.0, 0.0);
    if b2 != 0.0 {
        let delta = (c2 - a2) / 2.0;
        let wscale = f64::max(delta.abs(), b2.abs());
        let (x, y) = (delta / wscale, b2 / wscale);
        t = (if x >= 0.0 { y } else { -y }) / (x.abs() + (x * x + y * y).sqrt());
        cosine = 1.0 / (1.0 + t * t).sqrt();
        sine = t * cosine;
    }
    for i in 0..3 {
        q9[3 * i] = q[i];
        q9[3 * i + 1] = cosine * u[i] - sine * v[i];
        q9[3 * i + 2] = sine * u[i] + cosine * v[i];
    }
    (
        [
            dot(q, dq) * scale,
            (a2 - t * b2) * scale,
            (c2 + t * b2) * scale,
        ],
        q9,
    )
}

/// `F = U diag(sigma) V'` with proper rotations `U` and `V`, so a reflected
/// element has a negative last value (`snhSVD`).
fn svd(f: &M3) -> (M3, V3, M3) {
    const RELTOL: f64 = 4e-15;
    let scale = f.iter().fold(0.0, |s: f64, x| s.max(x.abs()));
    let mut a = f.map(|x| if scale != 0.0 { x / scale } else { 0.0 });
    let mut v = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    // One-sided Jacobi rotations.
    for _ in 0..24 {
        let mut converged = true;
        for p in 0..2 {
            for q in p + 1..3 {
                let (mut pp, mut qq, mut pq) = (0.0, 0.0, 0.0);
                for r in 0..3 {
                    pp += a[3 * r + p] * a[3 * r + p];
                    qq += a[3 * r + q] * a[3 * r + q];
                    pq += a[3 * r + p] * a[3 * r + q];
                }
                let (pp, qq, pq): (f64, f64, f64) = (pp, qq, pq);
                if pq.abs() <= RELTOL * pp.sqrt() * qq.sqrt() {
                    continue;
                }
                converged = false;
                let delta = (qq - pp) / 2.0;
                let t = (if delta >= 0.0 { pq } else { -pq })
                    / (delta.abs() + (delta * delta + pq * pq).sqrt());
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;
                for r in 0..3 {
                    for m in [&mut a, &mut v] {
                        let (x, y) = (m[3 * r + p], m[3 * r + q]);
                        m[3 * r + p] = c * x - s * y;
                        m[3 * r + q] = s * x + c * y;
                    }
                }
            }
        }
        if converged {
            break;
        }
    }
    let mut sigma: V3 =
        std::array::from_fn(|i| a[i] * a[i] + a[3 + i] * a[3 + i] + a[6 + i] * a[6 + i]);
    for i in 0..2 {
        for j in i + 1..3 {
            if sigma[j] > sigma[i] {
                sigma.swap(i, j);
                for r in 0..3 {
                    a.swap(3 * r + i, 3 * r + j);
                    v.swap(3 * r + i, 3 * r + j);
                }
            }
        }
    }
    let cr = cross([v[0], v[3], v[6]], [v[1], v[4], v[7]]);
    if cr[0] * v[2] + cr[1] * v[5] + cr[2] * v[8] < 0.0 {
        for r in 0..3 {
            v[3 * r + 2] = -v[3 * r + 2];
            a[3 * r + 2] = -a[3 * r + 2];
        }
    }
    let mut u: [V3; 3] = std::array::from_fn(|i| std::array::from_fn(|x| a[3 * x + i]));
    sigma[0] = norm(u[0]);
    if sigma[0] == 0.0 {
        return ([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], [0.0; 3], v);
    }
    u[0] = scl(u[0], 1.0 / sigma[0]);
    u[1] = add_scl(u[1], u[0], -dot(u[0], u[1]));
    let n = norm(u[1]);
    if n > 1e-12 * sigma[0] {
        u[1] = scl(u[1], 1.0 / n);
    } else {
        // Flattened to a line: any direction across it.
        let mut axis = 0;
        for x in 1..3 {
            if u[0][x].abs() < u[0][axis].abs() {
                axis = x;
            }
        }
        for x in 0..3 {
            u[1][x] = (if x == axis { 1.0 } else { 0.0 }) - u[0][axis] * u[0][x];
        }
        u[1] = scl(u[1], 1.0 / norm(u[1]));
    }
    u[2] = cross(u[0], u[1]);
    sigma[1] = 0.0;
    sigma[2] = 0.0;
    let mut rot = [0.0; 9];
    for x in 0..3 {
        sigma[1] += u[1][x] * a[3 * x + 1];
        sigma[2] += u[2][x] * a[3 * x + 2];
        for i in 0..3 {
            rot[3 * x + i] = u[i][x];
        }
    }
    (rot, scl(sigma, scale), v)
}

/// Whether a symmetric matrix is surely positive definite (`snhPositive3`).
fn positive3(a: &M3) -> bool {
    let tol = 1e-12 * a.iter().fold(0.0, |s: f64, x| s.max(x.abs()));
    if a[0] <= tol {
        return false;
    }
    let pivot = a[4] - a[1] * (a[1] / a[0]);
    if pivot <= tol {
        return false;
    }
    let cr = a[5] - a[1] * (a[2] / a[0]);
    a[8] - a[2] * (a[2] / a[0]) - cr * (cr / pivot) > tol
}

/// Twice the Hessian of `gamma·P(s)`, added to the edge metric
/// (`snhCubicMetric`).
fn cubic_metric(metric: &mut [f64; 36], s: &[f64; 6], gamma: f64) {
    const BASIS: [[f64; 6]; 6] = [
        [1.0, 0.0, 0.0, 0.5, 0.5, 0.0],
        [0.0, 0.0, 0.0, -0.5, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.5, 0.0, 0.5],
        [0.0, 0.0, 0.0, 0.0, 0.0, -0.5],
        [0.0, 0.0, 1.0, 0.0, 0.5, 0.5],
        [0.0, 0.0, 0.0, 0.0, -0.5, 0.0],
    ];
    let (a, b, c) = (s[0], s[2], s[4]);
    let d = (s[0] + s[2] - s[1]) / 2.0;
    let e = (s[0] + s[4] - s[5]) / 2.0;
    let f = (s[2] + s[4] - s[3]) / 2.0;
    for (j, h) in BASIS.iter().enumerate() {
        let dc = [
            h[1] * c + b * h[2] - 2.0 * f * h[5],
            h[0] * c + a * h[2] - 2.0 * e * h[4],
            h[0] * b + a * h[1] - 2.0 * d * h[3],
            h[4] * f + e * h[5] - h[2] * d - c * h[3],
            h[3] * f + d * h[5] - h[1] * e - b * h[4],
            h[3] * e + d * h[4] - h[0] * f - a * h[5],
        ];
        let dg = [
            dc[0] + dc[3] + dc[4],
            -dc[3],
            dc[1] + dc[3] + dc[5],
            -dc[5],
            dc[2] + dc[4] + dc[5],
            -dc[4],
        ];
        for i in 0..=j {
            let value = 2.0 * gamma * dg[i];
            metric[6 * i + j] += value;
            if i != j {
                metric[6 * j + i] += value;
            }
        }
    }
}

/// An element's material Hessian in its singular frame (`mjSnhHessian`): the
/// frame, the shape gradients in it, the block coupling the stretches and
/// the symmetric and skew modes off the diagonal.
pub struct Hessian {
    rotation: M3,
    gradient: [V3; 4],
    stretch: M3,
    symmetric: V3,
    skew: V3,
}

/// `snhProject`: the Hessian by the deformation gradient, each of its parts
/// clamped to be positive semidefinite. `x0` is the element at rest.
pub fn project(
    k: &[f64],
    edgevec: &[V3; 6],
    elongation: &[f64; 6],
    x0: &[V3; 4],
    size: V3,
) -> Hessian {
    // The shape functions' gradients, from the coordinates at rest.
    let rest: [V3; 3] =
        std::array::from_fn(|v| std::array::from_fn(|x| 2.0 * size[x] * (x0[v + 1][x] - x0[0][x])));
    let grad = [
        cross(rest[1], rest[2]),
        cross(rest[2], rest[0]),
        cross(rest[0], rest[1]),
    ]
    .map(|g| scl(g, k[23]));
    let mut f = [0.0; 9];
    for x in 0..3 {
        for y in 0..3 {
            f[3 * x + y] = -edgevec[0][x] * grad[0][y] + edgevec[2][x] * grad[1][y]
                - edgevec[4][x] * grad[2][y];
        }
    }
    let (rotation, sigma, v) = svd(&f);
    let mut gradient = [[0.0; 3]; 4];
    for i in 1..4 {
        gradient[i] = mat_t_vec(&v, grad[i - 1]);
        gradient[0] = sub(gradient[0], gradient[i]);
    }

    let mut metric = [0.0; 36];
    let mut id = 0;
    for a in 0..6 {
        for b in a..6 {
            metric[6 * a + b] = k[id];
            metric[6 * b + a] = k[id];
            id += 1;
        }
    }
    let mut tension = stretch_tension(k, elongation, 6);
    cubic(&mut tension, elongation, k[21]);
    cubic_metric(&mut metric, elongation, k[21]);
    let apply = |s: &[f64; 6]| -> [f64; 6] {
        std::array::from_fn(|e| {
            let mut t = 0.0;
            for a in 0..6 {
                t += metric[6 * e + a] * s[a];
            }
            t
        })
    };

    // The edges at rest, in the principal frame.
    let mut vertex = [[0.0; 3]; 4];
    for i in 1..4 {
        vertex[i] = mat_t_vec(&v, rest[i - 1]);
    }
    let reference = EDGES.map(|e| sub(vertex[e[0]], vertex[e[1]]));
    let square: [[f64; 6]; 3] =
        std::array::from_fn(|i| std::array::from_fn(|e| reference[e][i] * reference[e][i]));
    let product = square.map(|s| apply(&s));
    let geo: V3 = std::array::from_fn(|i| mj_dot(&tension, &square[i], 6));

    let j3 = sigma[0] * sigma[1] * sigma[2];
    let volume_stiffness = 2.0 * k[22];
    let pressure = volume_stiffness * (j3 - 1.0);
    let cof = [
        sigma[1] * sigma[2],
        sigma[0] * sigma[2],
        sigma[0] * sigma[1],
    ];
    let mut a = [0.0; 9];
    for i in 0..3 {
        for j in i..3 {
            let value = 2.0 * sigma[i] * sigma[j] * mj_dot(&square[i], &product[j], 6)
                + volume_stiffness * cof[i] * cof[j]
                + if i == j {
                    geo[i]
                } else {
                    pressure * sigma[3 - i - j]
                };
            a[3 * i + j] = value;
            a[3 * j + i] = value;
        }
    }
    let stretch = if positive3(&a) {
        a
    } else {
        let (value, q) = eigen3(&a);
        let mut s = [0.0; 9];
        for e in 0..3 {
            let weight = f64::max(0.0, value[e]);
            for i in 0..3 {
                for j in 0..3 {
                    s[3 * i + j] += weight * q[3 * i + e] * q[3 * j + e];
                }
            }
        }
        s
    };

    let (mut symmetric, mut skew) = ([0.0; 3], [0.0; 3]);
    let mut mode = 0;
    for i in 0..3 {
        for j in i + 1..3 {
            let direction: [f64; 6] = std::array::from_fn(|e| reference[e][i] * reference[e][j]);
            let material = mj_dot(&direction, &apply(&direction), 6);
            let geometric = (geo[i] + geo[j]) / 2.0;
            let (sum, diff) = (sigma[i] + sigma[j], sigma[i] - sigma[j]);
            let cr = pressure * sigma[3 - i - j];
            symmetric[mode] = f64::max(0.0, sum * sum * material + geometric - cr);
            skew[mode] = f64::max(0.0, diff * diff * material + geometric + cr);
            mode += 1;
        }
    }
    Hessian {
        rotation,
        gradient,
        stretch,
        symmetric,
        skew,
    }
}

impl Hessian {
    /// The block between two vertices, in the world (`snhProjectedBlock`).
    pub fn block(&self, i: usize, j: usize) -> M3 {
        let (a, b) = (&self.gradient[i], &self.gradient[j]);
        let mut local = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                local[3 * r + c] = self.stretch[3 * r + c] * a[r] * b[c];
            }
        }
        let mut mode = 0;
        for r in 0..3 {
            for c in r + 1..3 {
                let sum = (self.symmetric[mode] + self.skew[mode]) / 2.0;
                let diff = (self.symmetric[mode] - self.skew[mode]) / 2.0;
                mode += 1;
                local[4 * r] += sum * a[c] * b[c];
                local[4 * c] += sum * a[r] * b[r];
                local[3 * r + c] += diff * a[c] * b[r];
                local[3 * c + r] += diff * a[r] * b[c];
            }
        }
        let u = &self.rotation;
        let t = mat_mul(u, &local);
        let mut out = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                out[3 * r + c] =
                    t[3 * r] * u[3 * c] + t[3 * r + 1] * u[3 * c + 1] + t[3 * r + 2] * u[3 * c + 2];
            }
        }
        out
    }
}
