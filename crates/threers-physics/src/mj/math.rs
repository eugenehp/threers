//! The small double-precision algebra MuJoCo's pipeline runs on: 3-vectors,
//! quaternions `[w, x, y, z]`, row-major 3×3 matrices, and spatial vectors
//! `[angular; linear]` with MuJoCo's 10-number inertias.

pub type V3 = [f64; 3];
pub type Q4 = [f64; 4];
pub type M3 = [f64; 9];
pub type S6 = [f64; 6];

/// MuJoCo's smallest meaningful value (`mjMINVAL`).
pub const MINVAL: f64 = 1e-15;

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scl(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn add_scl(a: V3, b: V3, s: f64) -> V3 {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// MuJoCo's `mju_dot`: four interleaved partial sums, then the tail, in
/// the order its vector code adds them.
pub fn mj_dot(a: &[f64], b: &[f64], n: usize) -> f64 {
    let mut i = 0;
    let mut res = 0.0;
    if n >= 4 {
        let (mut r0, mut r1, mut r2, mut r3) = (0.0, 0.0, 0.0, 0.0);
        while i + 4 <= n {
            r0 += a[i] * b[i];
            r1 += a[i + 1] * b[i + 1];
            r2 += a[i + 2] * b[i + 2];
            r3 += a[i + 3] * b[i + 3];
            i += 4;
        }
        res = (r0 + r2) + (r1 + r3);
    }
    match n - i {
        3 => res += a[i] * b[i] + a[i + 1] * b[i + 1] + a[i + 2] * b[i + 2],
        2 => res += a[i] * b[i] + a[i + 1] * b[i + 1],
        1 => res += a[i] * b[i],
        _ => {}
    }
    res
}

/// MuJoCo's `mju_norm`.
pub fn mj_norm(a: &[f64]) -> f64 {
    mj_dot(a, a, a.len()).sqrt()
}

/// MuJoCo's dense Cholesky (`mju_cholFactor`), in place on the lower
/// triangle, diagonals below `mindiag` raised to it; the rank.
pub fn chol_factor(mat: &mut [f64], n: usize, mindiag: f64) -> usize {
    let mut rank = n;
    for j in 0..n {
        let mut tmp = mat[j * (n + 1)];
        if j > 0 {
            tmp -= mj_dot(&mat[j * n..], &mat[j * n..], j);
        }
        if tmp < mindiag {
            tmp = mindiag;
            rank -= 1;
        }
        mat[j * (n + 1)] = tmp.sqrt();
        let inv = 1.0 / mat[j * (n + 1)];
        for i in j + 1..n {
            let dt = mj_dot(&mat[i * n..], &mat[j * n..], j);
            mat[i * n + j] = (mat[i * n + j] - dt) * inv;
        }
    }
    rank
}

/// MuJoCo's dense Cholesky solve (`mju_cholSolve`).
pub fn chol_solve(mat: &[f64], vec: &[f64], n: usize) -> Vec<f64> {
    let mut res = vec.to_vec();
    for i in 0..n {
        if i > 0 {
            res[i] -= mj_dot(&mat[i * n..], &res, i);
        }
        res[i] /= mat[i * (n + 1)];
    }
    for i in (0..n).rev() {
        for j in i + 1..n {
            res[i] -= mat[j * n + i] * res[j];
        }
        res[i] /= mat[i * (n + 1)];
    }
    res
}

/// MuJoCo's rank-one Cholesky update `L·Lᵀ ± x·xᵀ` (`mju_cholUpdate`);
/// `x` is used up; the rank.
pub fn chol_update(mat: &mut [f64], x: &mut [f64], n: usize, plus: bool) -> usize {
    let mut rank = n;
    for k in 0..n {
        if x[k] == 0.0 {
            continue;
        }
        let lkk = mat[k * (n + 1)];
        let mut tmp = lkk * lkk + if plus { x[k] * x[k] } else { -x[k] * x[k] };
        if tmp < MINVAL {
            tmp = MINVAL;
            rank -= 1;
        }
        let r = tmp.sqrt();
        let c = r / lkk;
        let cinv = 1.0 / c;
        let s = x[k] / lkk;
        mat[k * (n + 1)] = r;
        if plus {
            for i in k + 1..n {
                mat[i * n + k] = (mat[i * n + k] + s * x[i]) * cinv;
            }
        } else {
            for i in k + 1..n {
                mat[i * n + k] = (mat[i * n + k] - s * x[i]) * cinv;
            }
        }
        for i in k + 1..n {
            x[i] = c * x[i] - s * mat[i * n + k];
        }
    }
    rank
}

/// MuJoCo's `mju_dotSparse`: `a` packed, `b` read at `ind`.
pub fn mj_dot_sparse(a: &[f64], b: &[f64], ind: &[usize]) -> f64 {
    let n = ind.len();
    let mut i = 0;
    let (mut r0, mut r1, mut r2, mut r3) = (0.0, 0.0, 0.0, 0.0);
    while i + 4 <= n {
        r0 += a[i] * b[ind[i]];
        r1 += a[i + 1] * b[ind[i + 1]];
        r2 += a[i + 2] * b[ind[i + 2]];
        r3 += a[i + 3] * b[ind[i + 3]];
        i += 4;
    }
    let mut res = (r0 + r2) + (r1 + r3);
    while i < n {
        res += a[i] * b[ind[i]];
        i += 1;
    }
    res
}

/// MuJoCo's `L'·D·L` factorization of the mass matrix (`mj_factorI`),
/// kept dense: each dof's row holds its ancestors (`rows[k]`, ascending;
/// none for a dof of a diagonal block), eliminated from the last dof up.
/// The strict lower part of `mat` becomes `L`, `diaginv` `1/D`.
pub fn factor_ld(mat: &mut [f64], diaginv: &mut [f64], rows: &[Vec<usize>]) {
    let nv = diaginv.len();
    for j in (0..nv).rev() {
        let inv_d = 1.0 / mat[j * nv + j];
        diaginv[j] = inv_d;
        for &i in rows[j].iter().rev() {
            let s = -mat[j * nv + i] * inv_d;
            for &c in &rows[i] {
                mat[i * nv + c] += mat[j * nv + c] * s;
            }
            mat[i * nv + i] += mat[j * nv + i] * s;
        }
        for &c in &rows[j] {
            mat[j * nv + c] *= inv_d;
        }
    }
}

/// `x = (L'·D·L)⁻¹ x` (`mj_solveLD`).
pub fn solve_ld(l: &[f64], diaginv: &[f64], rows: &[Vec<usize>], x: &mut [f64]) {
    let nv = diaginv.len();
    for k in (0..nv).rev() {
        if rows[k].is_empty() {
            continue;
        }
        let xk = x[k];
        if xk != 0.0 {
            for &c in &rows[k] {
                x[c] -= l[k * nv + c] * xk;
            }
        }
    }
    for k in 0..nv {
        x[k] *= diaginv[k];
    }
    let mut packed = Vec::new();
    for k in 0..nv {
        if rows[k].is_empty() {
            continue;
        }
        packed.clear();
        packed.extend(rows[k].iter().map(|&c| l[k * nv + c]));
        x[k] -= mj_dot_sparse(&packed, x, &rows[k]);
    }
}

pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// `a` made unit, and its length before; a vector too short is left
/// `[1, 0, 0]` as MuJoCo leaves it.
pub fn normalize(a: &mut V3) -> f64 {
    let n = norm(*a);
    if n < MINVAL {
        *a = [1.0, 0.0, 0.0];
    } else {
        *a = scl(*a, 1.0 / n);
    }
    n
}

/// MuJoCo's `mju_normalize4`: times `1/norm`, left alone within `MINVAL`
/// of unit length.
pub fn quat_normalize(q: &mut Q4) -> f64 {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n < MINVAL {
        *q = [1.0, 0.0, 0.0, 0.0];
    } else if (n - 1.0).abs() > MINVAL {
        let inv = 1.0 / n;
        for x in q.iter_mut() {
            *x *= inv;
        }
    }
    n
}

pub fn quat_mul(a: Q4, b: Q4) -> Q4 {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

pub fn quat_neg(q: Q4) -> Q4 {
    [q[0], -q[1], -q[2], -q[3]]
}

/// `quat · (0, axis)`.
pub fn quat_mul_axis(q: Q4, a: V3) -> Q4 {
    [
        -q[1] * a[0] - q[2] * a[1] - q[3] * a[2],
        q[0] * a[0] + q[2] * a[2] - q[3] * a[1],
        q[0] * a[1] + q[3] * a[0] - q[1] * a[2],
        q[0] * a[2] + q[1] * a[1] - q[2] * a[0],
    ]
}

pub fn rot_vec_quat(v: V3, q: Q4) -> V3 {
    if v == [0.0; 3] {
        return v;
    }
    if q == [1.0, 0.0, 0.0, 0.0] {
        return v;
    }
    let t = [
        q[0] * v[0] + q[2] * v[2] - q[3] * v[1],
        q[0] * v[1] + q[3] * v[0] - q[1] * v[2],
        q[0] * v[2] + q[1] * v[1] - q[2] * v[0],
    ];
    [
        v[0] + 2.0 * (q[2] * t[2] - q[3] * t[1]),
        v[1] + 2.0 * (q[3] * t[0] - q[1] * t[2]),
        v[2] + 2.0 * (q[1] * t[1] - q[2] * t[0]),
    ]
}

pub fn axis_angle_quat(axis: V3, angle: f64) -> Q4 {
    if angle == 0.0 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    let (s, c) = (angle * 0.5).sin_cos();
    [c, axis[0] * s, axis[1] * s, axis[2] * s]
}

/// The rotation a quaternion difference makes, as a rotation vector over
/// `dt` (MuJoCo's `mju_quat2Vel`).
pub fn quat_to_vel(q: Q4, dt: f64) -> V3 {
    let mut axis = [q[1], q[2], q[3]];
    let sin_half = norm(axis);
    if sin_half >= MINVAL {
        axis = scl(axis, 1.0 / sin_half);
    } else {
        axis = [1.0, 0.0, 0.0];
    }
    let mut speed = 2.0 * sin_half.atan2(q[0]);
    if speed > std::f64::consts::PI {
        speed -= 2.0 * std::f64::consts::PI;
    }
    scl(axis, speed / dt)
}

/// `qb · quat(res) = qa`: the rotation from `qb` to `qa`, as a vector.
pub fn sub_quat(qa: Q4, qb: Q4) -> V3 {
    quat_to_vel(quat_mul(quat_neg(qb), qa), 1.0)
}

/// Rotate `q` by the rotation vector `vel · scale`, in its own frame.
pub fn quat_integrate(q: &mut Q4, vel: V3, scale: f64) {
    let mut axis = vel;
    let n = norm(axis);
    let angle = scale * n;
    if n >= MINVAL {
        axis = scl(axis, 1.0 / n);
    } else {
        axis = [1.0, 0.0, 0.0];
    }
    let r = axis_angle_quat(axis, angle);
    quat_normalize(q);
    *q = quat_mul(*q, r);
}

/// `0.5 · q · (0, w)`.
pub fn deriv_quat(q: Q4, w: V3) -> Q4 {
    let r = quat_mul_axis(q, w);
    [0.5 * r[0], 0.5 * r[1], 0.5 * r[2], 0.5 * r[3]]
}

pub fn quat_to_mat(q: Q4) -> M3 {
    if q == [1.0, 0.0, 0.0, 0.0] {
        return [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    }
    let (q0, q1, q2, q3) = (q[0], q[1], q[2], q[3]);
    let (q00, q01, q02, q03) = (q0 * q0, q0 * q1, q0 * q2, q0 * q3);
    let (q11, q12, q13) = (q1 * q1, q1 * q2, q1 * q3);
    let (q22, q23, q33) = (q2 * q2, q2 * q3, q3 * q3);
    [
        q00 + q11 - q22 - q33,
        2.0 * (q12 - q03),
        2.0 * (q13 + q02),
        2.0 * (q12 + q03),
        q00 - q11 + q22 - q33,
        2.0 * (q23 - q01),
        2.0 * (q13 - q02),
        2.0 * (q23 + q01),
        q00 - q11 - q22 + q33,
    ]
}

/// A rotation matrix's quaternion (MuJoCo's `mju_mat2Quat`).
pub fn mat_to_quat(m: M3) -> Q4 {
    let mut q;
    if m[0] + m[4] + m[8] > 0.0 {
        let w = 0.5 * (1.0 + m[0] + m[4] + m[8]).sqrt();
        q = [
            w,
            0.25 * (m[7] - m[5]) / w,
            0.25 * (m[2] - m[6]) / w,
            0.25 * (m[3] - m[1]) / w,
        ];
    } else if m[0] > m[4] && m[0] > m[8] {
        let x = 0.5 * (1.0 + m[0] - m[4] - m[8]).sqrt();
        q = [
            0.25 * (m[7] - m[5]) / x,
            x,
            0.25 * (m[1] + m[3]) / x,
            0.25 * (m[2] + m[6]) / x,
        ];
    } else if m[4] > m[8] {
        let y = 0.5 * (1.0 - m[0] + m[4] - m[8]).sqrt();
        q = [
            0.25 * (m[2] - m[6]) / y,
            0.25 * (m[1] + m[3]) / y,
            y,
            0.25 * (m[5] + m[7]) / y,
        ];
    } else {
        let z = 0.5 * (1.0 - m[0] - m[4] + m[8]).sqrt();
        q = [
            0.25 * (m[3] - m[1]) / z,
            0.25 * (m[2] + m[6]) / z,
            0.25 * (m[5] + m[7]) / z,
            z,
        ];
    }
    quat_normalize(&mut q);
    q
}

pub fn mat_vec(m: &M3, v: V3) -> V3 {
    [
        m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
        m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
        m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
    ]
}

pub fn mat_t_vec(m: &M3, v: V3) -> V3 {
    [
        m[0] * v[0] + m[3] * v[1] + m[6] * v[2],
        m[1] * v[0] + m[4] * v[1] + m[7] * v[2],
        m[2] * v[0] + m[5] * v[1] + m[8] * v[2],
    ]
}

pub fn mat_mul(a: &M3, b: &M3) -> M3 {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[3 * i + j] = (0..3).map(|k| a[3 * i + k] * b[3 * k + j]).sum();
        }
    }
    r
}

/// `aᵀ · b`.
pub fn mat_t_mul(a: &M3, b: &M3) -> M3 {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[3 * i + j] = (0..3).map(|k| a[3 * k + i] * b[3 * k + j]).sum();
        }
    }
    r
}

/// Column `k` of a row-major matrix.
pub fn col(m: &M3, k: usize) -> V3 {
    [m[k], m[3 + k], m[6 + k]]
}

/// `mji_crossMotion`, its two halves summed as MuJoCo sums them.
pub fn cross_motion(vel: &S6, v: &S6) -> S6 {
    [
        -vel[2] * v[1] + vel[1] * v[2],
        vel[2] * v[0] - vel[0] * v[2],
        -vel[1] * v[0] + vel[0] * v[1],
        (-vel[2] * v[4] + vel[1] * v[5]) + (-vel[5] * v[1] + vel[4] * v[2]),
        (vel[2] * v[3] - vel[0] * v[5]) + (vel[5] * v[0] - vel[3] * v[2]),
        (-vel[1] * v[3] + vel[0] * v[4]) + (-vel[4] * v[0] + vel[3] * v[1]),
    ]
}

/// `mji_crossForce`.
pub fn cross_force(vel: &S6, f: &S6) -> S6 {
    [
        (-vel[2] * f[1] + vel[1] * f[2]) + (-vel[5] * f[4] + vel[4] * f[5]),
        (vel[2] * f[0] - vel[0] * f[2]) + (vel[5] * f[3] - vel[3] * f[5]),
        (-vel[1] * f[0] + vel[0] * f[1]) + (-vel[4] * f[3] + vel[3] * f[4]),
        -vel[2] * f[4] + vel[1] * f[5],
        vel[2] * f[3] - vel[0] * f[5],
        -vel[1] * f[3] + vel[0] * f[4],
    ]
}

/// MuJoCo's com-based inertia `[I (6, xx yy zz xy xz yz), m·c (3), m]` of a
/// body with principal moments `inert` in frame `mat`, its centre `dif` from
/// the com frame's origin.
pub fn inert_com(inert: V3, mat: &M3, dif: V3, mass: f64) -> [f64; 10] {
    let tmp = [
        mat[0] * inert[0],
        mat[3] * inert[0],
        mat[6] * inert[0],
        mat[1] * inert[1],
        mat[4] * inert[1],
        mat[7] * inert[1],
        mat[2] * inert[2],
        mat[5] * inert[2],
        mat[8] * inert[2],
    ];
    let mut r = [0.0; 10];
    r[0] = mat[0] * tmp[0] + mat[1] * tmp[3] + mat[2] * tmp[6];
    r[1] = mat[3] * tmp[1] + mat[4] * tmp[4] + mat[5] * tmp[7];
    r[2] = mat[6] * tmp[2] + mat[7] * tmp[5] + mat[8] * tmp[8];
    r[3] = mat[0] * tmp[1] + mat[1] * tmp[4] + mat[2] * tmp[7];
    r[4] = mat[0] * tmp[2] + mat[1] * tmp[5] + mat[2] * tmp[8];
    r[5] = mat[3] * tmp[2] + mat[4] * tmp[5] + mat[5] * tmp[8];
    r[0] += mass * (dif[1] * dif[1] + dif[2] * dif[2]);
    r[1] += mass * (dif[0] * dif[0] + dif[2] * dif[2]);
    r[2] += mass * (dif[0] * dif[0] + dif[1] * dif[1]);
    r[3] -= mass * dif[0] * dif[1];
    r[4] -= mass * dif[0] * dif[2];
    r[5] -= mass * dif[1] * dif[2];
    r[6] = mass * dif[0];
    r[7] = mass * dif[1];
    r[8] = mass * dif[2];
    r[9] = mass;
    r
}

pub fn mul_inert_vec(i: &[f64; 10], v: &S6) -> S6 {
    [
        i[0] * v[0] + i[3] * v[1] + i[4] * v[2] - i[8] * v[4] + i[7] * v[5],
        i[3] * v[0] + i[1] * v[1] + i[5] * v[2] + i[8] * v[3] - i[6] * v[5],
        i[4] * v[0] + i[5] * v[1] + i[2] * v[2] - i[7] * v[3] + i[6] * v[4],
        i[8] * v[1] - i[7] * v[2] + i[9] * v[3],
        i[6] * v[2] - i[8] * v[0] + i[9] * v[4],
        i[7] * v[0] - i[6] * v[1] + i[9] * v[5],
    ]
}

/// `mji_dot6`, in `mju_dot`'s order.
pub fn dot6(a: &S6, b: &S6) -> f64 {
    ((a[0] * b[0] + a[2] * b[2]) + (a[1] * b[1] + a[3] * b[3])) + (a[4] * b[4] + a[5] * b[5])
}

/// Complete a contact frame from its first row (the normal) and, when
/// given, its second (MuJoCo's `mju_makeFrame`).
pub fn make_frame(frame: &mut [f64; 9]) {
    let mut x = [frame[0], frame[1], frame[2]];
    normalize(&mut x);
    let mut y = [frame[3], frame[4], frame[5]];
    if dot(y, y) < 0.25 {
        y = if x[1] < 0.5 && x[1] > -0.5 {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
    }
    y = sub(y, scl(x, dot(x, y)));
    normalize(&mut y);
    let z = cross(x, y);
    *frame = [x[0], x[1], x[2], y[0], y[1], y[2], z[0], z[1], z[2]];
}

/// MuJoCo's compiler's `mjuu_normvec`: unit length, left alone when the
/// norm is already within 1e-14 of one.
pub fn normvec<const N: usize>(v: &mut [f64; N]) -> f64 {
    let mut n = 0.0;
    for x in v.iter() {
        n += x * x;
    }
    if n < 1e-14 {
        return 0.0;
    }
    let n = n.sqrt();
    if (n - 1.0).abs() > 1e-14 {
        for x in v.iter_mut() {
            *x /= n;
        }
    }
    n
}

/// The compiler's quaternion product (`mjuu_mulquat`), normalized.
pub fn user_mul_quat(a: Q4, b: Q4) -> Q4 {
    let mut q = quat_mul(a, b);
    normvec(&mut q);
    q
}

/// Eigen-decomposition of a symmetric 3×3 matrix by Jacobi rotations, as
/// MuJoCo's compiler's `mjuu_eig3` does it: eigenvalues in decreasing order and the
/// quaternion whose matrix's columns are the eigenvectors.
pub fn eig3(mat: &M3) -> (V3, Q4) {
    const EPS: f64 = 1e-12;
    let mut quat: Q4 = [1.0, 0.0, 0.0, 0.0];
    let mut eigval = [0.0; 3];
    for _ in 0..500 {
        let v = quat_to_mat(quat);
        let d = mat_mul(&mat_t_mul(&v, mat), &v);
        eigval = [d[0], d[4], d[8]];
        let (rk, ck, rotk) = if d[1].abs() > d[2].abs() && d[1].abs() > d[5].abs() {
            (0, 1, 2)
        } else if d[2].abs() > d[5].abs() {
            (0, 2, 1)
        } else {
            (1, 2, 0)
        };
        if d[3 * rk + ck].abs() < EPS {
            break;
        }
        let tau = (d[4 * ck] - d[4 * rk]) / (2.0 * d[3 * rk + ck]);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        if c > 1.0 - EPS {
            break;
        }
        let mut tmp = [0.0; 4];
        tmp[rotk + 1] = if tau >= 0.0 {
            -(0.5 - 0.5 * c).sqrt()
        } else {
            (0.5 - 0.5 * c).sqrt()
        };
        if rotk == 1 {
            tmp[rotk + 1] = -tmp[rotk + 1];
        }
        tmp[0] = (1.0 - tmp[rotk + 1] * tmp[rotk + 1]).sqrt();
        normvec(&mut tmp);
        quat = user_mul_quat(quat, tmp);
        normvec(&mut quat);
    }
    for j in 0..3 {
        let j1 = j % 2;
        if eigval[j1] + EPS < eigval[j1 + 1] {
            eigval.swap(j1, j1 + 1);
            // MuJoCo's literal, a few ulp off 1/√2.
            #[allow(clippy::approx_constant)]
            let mut tmp = [0.707106781186548, 0.0, 0.0, 0.0];
            tmp[(j1 + 2) % 3 + 1] = tmp[0];
            quat = user_mul_quat(quat, tmp);
            normvec(&mut quat);
        }
    }
    (eigval, quat)
}

/// Dense Cholesky `L·Lᵀ = A` in place (lower triangle), `n × n` row-major;
/// `false` when `A` is not positive definite.
pub fn cholesky(a: &mut [f64], n: usize) -> bool {
    for j in 0..n {
        let mut s = a[j * n + j];
        for k in 0..j {
            s -= a[j * n + k] * a[j * n + k];
        }
        if s <= 0.0 {
            return false;
        }
        let d = s.sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
    true
}

/// Solve `L·Lᵀ x = b` in place with a factor from [`cholesky`].
pub fn cholesky_solve(l: &[f64], n: usize, x: &mut [f64]) {
    for i in 0..n {
        let mut s = x[i];
        for k in 0..i {
            s -= l[i * n + k] * x[k];
        }
        x[i] = s / l[i * n + i];
    }
    for i in (0..n).rev() {
        let mut s = x[i];
        for k in i + 1..n {
            s -= l[k * n + i] * x[k];
        }
        x[i] = s / l[i * n + i];
    }
}

/// The minimal rotation taking +Z to `vec` (MuJoCo's `mju_quatZ2Vec`).
/// The compiler's `mjuu_z2quat`: the turn taking `z` to (unit) `vec`,
/// about `z × vec`.
pub fn user_z2quat(vec: V3) -> Q4 {
    let mut axis = [
        0.0 * vec[2] - 1.0 * vec[1],
        1.0 * vec[0] - 0.0 * vec[2],
        0.0 * vec[1] - 0.0 * vec[0],
    ];
    let s = normvec(&mut axis);
    if s < 1e-10 {
        axis = [1.0, 0.0, 0.0];
    }
    let ang = s.atan2(vec[2]);
    let (c, sn) = ((ang / 2.0).cos(), (ang / 2.0).sin());
    [c, axis[0] * sn, axis[1] * sn, axis[2] * sn]
}

pub fn quat_z2vec(vec: V3) -> Q4 {
    let mut vn = vec;
    if norm(vn) < MINVAL {
        return [1.0, 0.0, 0.0, 0.0];
    }
    normalize(&mut vn);
    let mut axis = cross([0.0, 0.0, 1.0], vn);
    let a = norm(axis);
    if a.abs() < MINVAL {
        return if dot(vn, [0.0, 0.0, 1.0]) < 0.0 {
            [0.0, 1.0, 0.0, 0.0]
        } else {
            [1.0, 0.0, 0.0, 0.0]
        };
    }
    axis = scl(axis, 1.0 / a);
    axis_angle_quat(axis, a.atan2(dot(vn, [0.0, 0.0, 1.0])))
}
