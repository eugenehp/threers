//! Curl noise: a velocity-like field that swirls without ever converging.
//!
//! Push particles along plain noise and they bunch up wherever the field
//! happens to point inward. Bridson's remedy (Bridson, Houriham and
//! Nordenstam, "Curl-Noise for Procedural Fluid Flow", 2007) is to take the
//! curl of a noise *potential* instead: the divergence of a curl is zero, so
//! the field has no sinks or sources and a cloud of particles stays a cloud.
//!
//! The potential here is three independent value-noise fields, one per
//! component. Each is a hashed lattice blended with the quintic fade
//! `6t^5 - 15t^4 + 10t^3`, whose first and second derivatives vanish at the
//! lattice points, so the gradient is continuous across cells. The gradient
//! is computed in closed form alongside the value — the curl needs nine
//! partial derivatives, and differencing would cost six more evaluations and
//! half the precision.

use crate::hash::pcg;
use threers_math::Vector3;

/// The lattice value at an integer point, in `[-1, 1)`. `salt` picks which
/// of the independent fields.
fn lattice(ix: i32, iy: i32, iz: i32, salt: u32) -> f32 {
    let h = pcg((ix as u32).wrapping_add(pcg(
        (iy as u32).wrapping_add(pcg((iz as u32).wrapping_add(salt)))
    )));
    (h >> 8) as f32 * (1.0 / 8_388_608.0) - 1.0
}

/// Value noise at `p` and its gradient: `(d/dx, d/dy, d/dz, value)`. The
/// value is in `[-1, 1)` and equals the lattice value at integer points.
pub fn noise(p: Vector3, salt: u32) -> [f32; 4] {
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (ix, iy, iz) = (fx as i32, fy as i32, fz as i32);
    let (tx, ty, tz) = (p.x - fx, p.y - fy, p.z - fz);
    // The fade and its derivative.
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let dfade = |t: f32| 30.0 * t * t * (t * (t - 2.0) + 1.0);
    let (ux, uy, uz) = (fade(tx), fade(ty), fade(tz));
    let (dx, dy, dz) = (dfade(tx), dfade(ty), dfade(tz));

    // The cell's corners, named by which of x, y, z is at the far side.
    let c000 = lattice(ix, iy, iz, salt);
    let c100 = lattice(ix.wrapping_add(1), iy, iz, salt);
    let c010 = lattice(ix, iy.wrapping_add(1), iz, salt);
    let c110 = lattice(ix.wrapping_add(1), iy.wrapping_add(1), iz, salt);
    let c001 = lattice(ix, iy, iz.wrapping_add(1), salt);
    let c101 = lattice(ix.wrapping_add(1), iy, iz.wrapping_add(1), salt);
    let c011 = lattice(ix, iy.wrapping_add(1), iz.wrapping_add(1), salt);
    let c111 = lattice(
        ix.wrapping_add(1),
        iy.wrapping_add(1),
        iz.wrapping_add(1),
        salt,
    );

    // Trilinear interpolation multiplied out into a polynomial in the three
    // fades, which is the form the derivative falls out of.
    let k1 = c100 - c000;
    let k2 = c010 - c000;
    let k3 = c001 - c000;
    let k4 = c000 - c100 - c010 + c110;
    let k5 = c000 - c010 - c001 + c011;
    let k6 = c000 - c100 - c001 + c101;
    let k7 = c100 - c000 + c010 - c110 + c001 - c101 - c011 + c111;

    let value = c000
        + k1 * ux
        + k2 * uy
        + k3 * uz
        + k4 * ux * uy
        + k5 * uy * uz
        + k6 * uz * ux
        + k7 * ux * uy * uz;
    [
        dx * (k1 + k4 * uy + k6 * uz + k7 * uy * uz),
        dy * (k2 + k5 * uz + k4 * ux + k7 * uz * ux),
        dz * (k3 + k6 * ux + k5 * uy + k7 * ux * uy),
        value,
    ]
}

/// The curl of the three-component noise potential at `p`.
///
/// Divergence-free by construction. Its components are sums of pairs of
/// gradient components, each bounded by the fade's steepest slope, 1.875,
/// times the largest step between lattice values, 2 — so no component can
/// exceed 7.5, and in practice the length is around 1.
pub fn curl(p: Vector3) -> Vector3 {
    let a = noise(p, 0x1F83_D9AB);
    let b = noise(p, 0x5BE0_CD19);
    let c = noise(p, 0x9B05_688C);
    Vector3::new(c[1] - b[2], a[2] - c[0], b[0] - a[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    fn sample_point(rng: &mut Rng) -> Vector3 {
        Vector3::new(
            rng.range(-40.0, 40.0),
            rng.range(-40.0, 40.0),
            rng.range(-40.0, 40.0),
        )
    }

    #[test]
    fn noise_is_the_lattice_value_at_lattice_points() {
        for (x, y, z) in [(0, 0, 0), (3, -7, 12), (-1, -1, -1), (100, 2, -55)] {
            let n = noise(Vector3::new(x as f32, y as f32, z as f32), 9);
            assert_eq!(n[3], lattice(x, y, z, 9));
            // The fade is flat there, so the gradient vanishes.
            assert_eq!([n[0], n[1], n[2]], [0.0; 3]);
        }
    }

    #[test]
    fn noise_is_trilinear_in_the_fades() {
        // Ground truth the slow way: nested interpolation along x, y, z.
        let mut rng = Rng::new(11);
        let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        for _ in 0..2000 {
            let p = sample_point(&mut rng);
            let (ix, iy, iz) = (p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32);
            let c = |dx: i32, dy: i32, dz: i32| lattice(ix + dx, iy + dy, iz + dz, 77) as f64;
            let (u, v, w) = (
                fade((p.x - p.x.floor()) as f64),
                fade((p.y - p.y.floor()) as f64),
                fade((p.z - p.z.floor()) as f64),
            );
            let near = mix(
                mix(c(0, 0, 0), c(1, 0, 0), u),
                mix(c(0, 1, 0), c(1, 1, 0), u),
                v,
            );
            let far = mix(
                mix(c(0, 0, 1), c(1, 0, 1), u),
                mix(c(0, 1, 1), c(1, 1, 1), u),
                v,
            );
            let truth = mix(near, far, w);
            assert!((noise(p, 77)[3] as f64 - truth).abs() < 2e-5, "at {p:?}");
        }
    }

    /// The noise value in f64 by the slow form, for differencing.
    fn noise_f64(p: [f64; 3], salt: u32) -> f64 {
        let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let f = [p[0].floor(), p[1].floor(), p[2].floor()];
        let c = |dx: i32, dy: i32, dz: i32| {
            lattice(f[0] as i32 + dx, f[1] as i32 + dy, f[2] as i32 + dz, salt) as f64
        };
        let (u, v, w) = (fade(p[0] - f[0]), fade(p[1] - f[1]), fade(p[2] - f[2]));
        let near = mix(
            mix(c(0, 0, 0), c(1, 0, 0), u),
            mix(c(0, 1, 0), c(1, 1, 0), u),
            v,
        );
        let far = mix(
            mix(c(0, 0, 1), c(1, 0, 1), u),
            mix(c(0, 1, 1), c(1, 1, 1), u),
            v,
        );
        mix(near, far, w)
    }

    #[test]
    fn the_gradient_is_the_derivative_of_the_value() {
        // Central differences of the f64 reference, with a step small enough
        // that their own error (h^2 times a third derivative) is below 1e-5.
        let mut rng = Rng::new(5);
        let h = 1e-4f64;
        for _ in 0..2000 {
            let p = sample_point(&mut rng);
            let q = [p.x as f64, p.y as f64, p.z as f64];
            let g = noise(p, 3);
            for axis in 0..3 {
                let (mut lo, mut hi) = (q, q);
                lo[axis] -= h;
                hi[axis] += h;
                // Keep both samples in the cell the point is in.
                if lo[axis].floor() != hi[axis].floor() {
                    continue;
                }
                let truth = (noise_f64(hi, 3) - noise_f64(lo, 3)) / (2.0 * h);
                assert!(
                    (g[axis] as f64 - truth).abs() < 2e-3,
                    "axis {axis} at {p:?}: {} vs {truth}",
                    g[axis]
                );
            }
        }
    }

    #[test]
    fn the_curl_has_no_divergence() {
        // The divergence by central differences is zero up to the
        // differences' own error; the same measure on the plain gradient of
        // one noise field — a field that does converge — is of order 1.
        let mut rng = Rng::new(21);
        let h = 1.0 / 256.0;
        let div = |f: &dyn Fn(Vector3) -> Vector3, p: Vector3| {
            let ex = Vector3::new(h, 0.0, 0.0);
            let ey = Vector3::new(0.0, h, 0.0);
            let ez = Vector3::new(0.0, 0.0, h);
            ((f(p + ex).x - f(p - ex).x)
                + (f(p + ey).y - f(p - ey).y)
                + (f(p + ez).z - f(p - ez).z))
                / (2.0 * h)
        };
        let grad = |p: Vector3| {
            let n = noise(p, 1);
            Vector3::new(n[0], n[1], n[2])
        };
        let (mut curl_div, mut grad_div, mut speed) = (0.0f32, 0.0f32, 0.0f32);
        let n = 3000;
        for _ in 0..n {
            let p = sample_point(&mut rng);
            curl_div += div(&curl, p).abs();
            grad_div += div(&grad, p).abs();
            speed += curl(p).length();
        }
        let (curl_div, grad_div, speed) =
            (curl_div / n as f32, grad_div / n as f32, speed / n as f32);
        assert!(curl_div < 0.02, "mean |div curl| = {curl_div}");
        assert!(grad_div > 1.0, "mean |div grad| = {grad_div}");
        assert!(speed > 0.5 && speed < 3.0, "mean |curl| = {speed}");
    }

    #[test]
    fn the_field_is_continuous_across_cells() {
        // Either side of a cell face, a hair apart, the curl barely differs.
        let mut rng = Rng::new(8);
        for _ in 0..500 {
            let mut p = sample_point(&mut rng);
            p.x = p.x.round();
            let e = Vector3::new(1e-4, 0.0, 0.0);
            assert!((curl(p + e) - curl(p - e)).length() < 0.02, "at {p:?}");
        }
    }
}
