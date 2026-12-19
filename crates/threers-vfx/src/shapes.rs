//! Where newborn particles appear and which way they set off: each shape as
//! a map from uniform random numbers to a uniformly distributed point.
//!
//! The CPU's copies of the WGSL the GPU back end writes; see
//! [`kernel`](crate::kernel).

use threers_math::Vector3;

/// A full turn.
pub const TAU: f32 = std::f32::consts::TAU;

/// A unit direction uniform over the spherical cap around `n` whose edge
/// makes an angle of cosine `cos_angle` with it; -1 is the whole sphere.
/// `(t, b, n)` is an orthonormal frame.
///
/// Uniform over a cap means uniform in the *cosine* of the polar angle
/// (Archimedes: a sphere's area between two parallel planes depends only on
/// how far apart they are), not in the angle, which would crowd the pole.
pub fn cap(t: Vector3, b: Vector3, n: Vector3, cos_angle: f32, u0: f32, u1: f32) -> Vector3 {
    let cos_theta = 1.0 - u0 * (1.0 - cos_angle);
    let sin_theta = (1.0 - cos_theta * cos_theta).max(0.0).sqrt();
    let phi = TAU * u1;
    t * (sin_theta * phi.cos()) + b * (sin_theta * phi.sin()) + n * cos_theta
}

/// A distance from a centre such that points at it, in uniformly random
/// directions, fill the shell between `inner` and `outer` evenly by volume:
/// the volume inside radius `r` grows as `r^3`, so it is the cube that is
/// uniform.
pub fn shell_radius(inner: f32, outer: f32, u: f32) -> f32 {
    let (i3, o3) = (inner * inner * inner, outer * outer * outer);
    (i3 + (o3 - i3) * u).powf(1.0 / 3.0)
}

/// The same for a ring in the plane, where area grows as `r^2`.
pub fn ring_radius(inner: f32, outer: f32, u: f32) -> f32 {
    let (i2, o2) = (inner * inner, outer * outer);
    (i2 + (o2 - i2) * u).sqrt()
}

/// A point of the box, each coordinate on its own.
pub fn in_box(min: Vector3, max: Vector3, u0: f32, u1: f32, u2: f32) -> Vector3 {
    Vector3::new(
        min.x + (max.x - min.x) * u0,
        min.y + (max.y - min.y) * u1,
        min.z + (max.z - min.z) * u2,
    )
}

/// A point of a ring in the plane of `t` and `b`.
pub fn in_disc(
    center: Vector3,
    t: Vector3,
    b: Vector3,
    inner: f32,
    outer: f32,
    u0: f32,
    u1: f32,
) -> Vector3 {
    let r = ring_radius(inner, outer, u0);
    let phi = TAU * u1;
    center + t * (r * phi.cos()) + b * (r * phi.sin())
}

/// `lo + (hi - lo) * u`.
pub fn mix(lo: f32, hi: f32, u: f32) -> f32 {
    lo + (hi - lo) * u
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::basis;
    use threers_math::Rng;

    const X: Vector3 = Vector3::new(1.0, 0.0, 0.0);
    const Y: Vector3 = Vector3::new(0.0, 1.0, 0.0);
    const Z: Vector3 = Vector3::new(0.0, 0.0, 1.0);

    #[test]
    fn a_cap_is_unit_inside_its_angle_and_uniform_in_area() {
        let mut rng = Rng::new(6);
        let n = Vector3::new(1.0, 2.0, -2.0) * (1.0 / 3.0);
        let (t, b) = basis(n);
        let cos_angle = 0.4f32.cos();
        // Split the cap into an inner cap and an outer band of equal area:
        // the dividing cosine is halfway between 1 and cos_angle.
        let half = (1.0 + cos_angle) / 2.0;
        let (mut inner, total) = (0, 40_000);
        let mut mean = Vector3::ZERO;
        for _ in 0..total {
            let d = cap(t, b, n, cos_angle, rng.f32(), rng.f32());
            assert!((d.length() - 1.0).abs() < 1e-5);
            assert!(d.dot(n) >= cos_angle - 1e-5);
            inner += (d.dot(n) > half) as u32;
            mean = mean + d * (1.0 / total as f32);
        }
        // A fair coin over 40000 throws is within 3 sigma = 300 of half.
        assert!(
            (inner as i32 - total / 2).abs() < 300,
            "{inner} of {total} in the inner half"
        );
        // No preferred side: the mean lies along the axis, at the mean cosine.
        assert!((mean - n * half).length() < 0.01);
    }

    #[test]
    fn the_whole_sphere_is_covered_evenly() {
        // Eight octants, 5000 expected in each, standard deviation 66.
        let mut rng = Rng::new(9);
        let mut octants = [0i32; 8];
        for _ in 0..40_000 {
            let d = cap(X, Y, Z, -1.0, rng.f32(), rng.f32());
            octants[(d.x > 0.0) as usize
                | ((d.y > 0.0) as usize) << 1
                | ((d.z > 0.0) as usize) << 2] += 1;
        }
        assert!(
            octants.iter().all(|&c| (c - 5000).abs() < 300),
            "{octants:?}"
        );
    }

    #[test]
    fn shells_and_rings_fill_evenly() {
        // Half the volume of a shell lies inside the radius whose cube is
        // the mean of the two radii's cubes; the same with squares for a ring.
        let mut rng = Rng::new(10);
        let (inner, outer) = (1.0f32, 3.0f32);
        let half_shell = ((inner.powi(3) + outer.powi(3)) / 2.0).cbrt();
        let half_ring = ((inner.powi(2) + outer.powi(2)) / 2.0).sqrt();
        let (mut shell, mut ring) = (0i32, 0i32);
        for _ in 0..40_000 {
            let r = shell_radius(inner, outer, rng.f32());
            assert!((inner - 1e-4..=outer + 1e-4).contains(&r));
            shell += (r < half_shell) as i32;
            let r = ring_radius(inner, outer, rng.f32());
            assert!((inner - 1e-4..=outer + 1e-4).contains(&r));
            ring += (r < half_ring) as i32;
        }
        assert!(
            (shell - 20_000).abs() < 300 && (ring - 20_000).abs() < 300,
            "{shell} {ring}"
        );
        // The ends are the ends.
        assert!((shell_radius(2.0, 2.0, 0.7) - 2.0).abs() < 1e-5);
        assert_eq!(shell_radius(0.0, 0.0, 0.3), 0.0);
        assert_eq!(ring_radius(0.0, 5.0, 0.0), 0.0);
    }

    #[test]
    fn a_disc_lies_in_its_plane() {
        let mut rng = Rng::new(12);
        let n = Vector3::new(2.0, -1.0, 2.0) * (1.0 / 3.0);
        let (t, b) = basis(n);
        let c = Vector3::new(4.0, 5.0, 6.0);
        for _ in 0..1000 {
            let p = in_disc(c, t, b, 0.5, 2.0, rng.f32(), rng.f32());
            assert!((p - c).dot(n).abs() < 1e-5);
            let r = (p - c).length();
            assert!((0.5 - 1e-4..=2.0 + 1e-4).contains(&r));
        }
    }

    #[test]
    fn a_box_spans_its_corners() {
        let (lo, hi) = (Vector3::new(-1.0, 2.0, 3.0), Vector3::new(1.0, 2.0, 7.0));
        assert_eq!(in_box(lo, hi, 0.0, 0.0, 0.0), lo);
        assert_eq!(in_box(lo, hi, 0.5, 0.9, 0.25), Vector3::new(0.0, 2.0, 4.0));
    }
}
