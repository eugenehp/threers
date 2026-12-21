//! Exact orientation and in-sphere tests on integer coordinates.
//!
//! Sites are snapped to an integer grid before triangulation (see
//! [`crate::delaunay`]), with every coordinate, super-tetrahedron included,
//! inside ±2²³. Differences then fit 25 bits, the lifted squares 50, and the
//! in-sphere determinant stays under 2¹²⁷: `i128` is exact. A floating-point
//! evaluation with Shewchuk's error bound answers first and the integer one
//! only when the float is too close to zero to trust.

/// Largest absolute coordinate the predicates accept.
pub const COORD_LIMIT: i64 = 1 << 23;

pub type P = [i64; 3];

#[inline]
fn sub(a: P, b: P) -> [i64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn f(v: [i64; 3]) -> [f64; 3] {
    [v[0] as f64, v[1] as f64, v[2] as f64]
}

const EPS: f64 = f64::EPSILON * 0.5;
// Shewchuk's A-bounds, doubled for margin.
const O3D_BOUND: f64 = 2.0 * (7.0 + 56.0 * EPS) * EPS;
const INS_BOUND: f64 = 2.0 * (16.0 + 224.0 * EPS) * EPS;

/// Sign of det[b−a, c−a, d−a]: positive when (a, b, c, d) is right-handed.
pub fn orient(a: P, b: P, c: P, d: P) -> i32 {
    let (u, v, w) = (sub(b, a), sub(c, a), sub(d, a));
    let (uf, vf, wf) = (f(u), f(v), f(w));
    let t0 = uf[0] * (vf[1] * wf[2] - vf[2] * wf[1]);
    let t1 = uf[1] * (vf[2] * wf[0] - vf[0] * wf[2]);
    let t2 = uf[2] * (vf[0] * wf[1] - vf[1] * wf[0]);
    let det = t0 + t1 + t2;
    let perm = uf[0].abs() * ((vf[1] * wf[2]).abs() + (vf[2] * wf[1]).abs())
        + uf[1].abs() * ((vf[2] * wf[0]).abs() + (vf[0] * wf[2]).abs())
        + uf[2].abs() * ((vf[0] * wf[1]).abs() + (vf[1] * wf[0]).abs());
    let bound = O3D_BOUND * perm;
    if det > bound {
        return 1;
    }
    if -det > bound {
        return -1;
    }
    let d = det3_i128(u, v, w);
    d.signum() as i32
}

#[inline]
fn det3_i128(u: [i64; 3], v: [i64; 3], w: [i64; 3]) -> i128 {
    let (u, v, w) = (
        [u[0] as i128, u[1] as i128, u[2] as i128],
        [v[0] as i128, v[1] as i128, v[2] as i128],
        [w[0] as i128, w[1] as i128, w[2] as i128],
    );
    u[0] * (v[1] * w[2] - v[2] * w[1])
        + u[1] * (v[2] * w[0] - v[0] * w[2])
        + u[2] * (v[0] * w[1] - v[1] * w[0])
}

/// For a right-handed (a, b, c, d): positive when e is strictly inside the
/// sphere through the four, zero on it, negative outside.
pub fn insphere(a: P, b: P, c: P, d: P, e: P) -> i32 {
    let r = [sub(a, e), sub(b, e), sub(c, e), sub(d, e)];
    let rf = [f(r[0]), f(r[1]), f(r[2]), f(r[3])];
    let lift = |v: [f64; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let m3 = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        a[0] * (b[1] * c[2] - b[2] * c[1])
            + a[1] * (b[2] * c[0] - b[0] * c[2])
            + a[2] * (b[0] * c[1] - b[1] * c[0])
    };
    let p3 = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        a[0].abs() * ((b[1] * c[2]).abs() + (b[2] * c[1]).abs())
            + a[1].abs() * ((b[2] * c[0]).abs() + (b[0] * c[2]).abs())
            + a[2].abs() * ((b[0] * c[1]).abs() + (b[1] * c[0]).abs())
    };
    let minors = [
        (rf[1], rf[2], rf[3]),
        (rf[0], rf[2], rf[3]),
        (rf[0], rf[1], rf[3]),
        (rf[0], rf[1], rf[2]),
    ];
    let sign = [-1.0, 1.0, -1.0, 1.0];
    let mut det = 0.0;
    let mut perm = 0.0;
    for i in 0..4 {
        let (a, b, c) = minors[i];
        det += sign[i] * lift(rf[i]) * m3(a, b, c);
        perm += lift(rf[i]) * p3(a, b, c);
    }
    // det4 with rows (x, y, z, |·|²) is negative inside for right-handed tets.
    let bound = INS_BOUND * perm;
    if det > bound {
        return -1;
    }
    if -det > bound {
        return 1;
    }
    let li = |v: [i64; 3]| (v[0] as i128).pow(2) + (v[1] as i128).pow(2) + (v[2] as i128).pow(2);
    let d = -li(r[0]) * det3_i128(r[1], r[2], r[3]) + li(r[1]) * det3_i128(r[0], r[2], r[3])
        - li(r[2]) * det3_i128(r[0], r[1], r[3])
        + li(r[3]) * det3_i128(r[0], r[1], r[2]);
    -(d.signum() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_tet_signs() {
        let (a, b, c, d) = ([0, 0, 0], [8, 0, 0], [0, 8, 0], [0, 0, 8]);
        assert_eq!(orient(a, b, c, d), 1);
        assert_eq!(orient(b, a, c, d), -1);
        assert_eq!(orient(a, b, c, [3, 3, 0]), 0);
        assert_eq!(insphere(a, b, c, d, [2, 2, 2]), 1);
        assert_eq!(insphere(a, b, c, d, [9, 9, 9]), -1);
        // (8, 8, 8) lies on the sphere through the cube corners.
        assert_eq!(insphere(a, b, c, d, [8, 8, 8]), 0);
    }

    #[test]
    fn exact_at_the_coordinate_limit() {
        let m = COORD_LIMIT;
        let (a, b, c, d) = ([m, m, m], [m, -m, -m], [-m, m, -m], [-m, -m, m]);
        let o = orient(a, b, c, d);
        assert_ne!(o, 0);
        let (a, b) = if o > 0 { (a, b) } else { (b, a) };
        assert_eq!(insphere(a, b, c, d, [0, 0, 0]), 1);
        assert_eq!(insphere(a, b, c, d, [-m, -m, -m]), 0);
        // One unit inside a sphere of radius ~2^23.6: only exact arithmetic sees it.
        assert_eq!(insphere(a, b, c, d, [-m + 1, -m, -m]), 1);
        assert_eq!(insphere(a, b, c, d, [-m, -m, -m - 1]), -1);
    }
}
