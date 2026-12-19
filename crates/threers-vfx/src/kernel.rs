//! The formulas of one particle step: the integrator and the forces.
//!
//! These are the CPU's half of a pair. [`gpu`](crate::gpu) carries the same
//! formulas as WGSL text, operation for operation, and the crate's tests run
//! that text in an interpreter against these functions. Change one and the
//! other has to change with it.

use crate::noise::curl;
use threers_math::Vector3;

/// `(1 - e^-z) / z`, the factor by which drag shortens a step's worth of
/// acceleration: 1 with no drag, falling toward `1/z`.
///
/// Below 0.5 it is summed as a series, because the closed form subtracts two
/// numbers that agree in most of their digits there; the first term left out,
/// `z^8/9!`, is under 1.1e-8 at the switch, below what an `f32` can show.
pub fn phi1(z: f32) -> f32 {
    if z < 0.5 {
        // 1 - z/2 + z^2/6 - z^3/24 + ... as nested multiplications.
        1.0 - z
            * (1.0 / 2.0)
            * (1.0
                - z * (1.0 / 3.0)
                    * (1.0
                        - z * (1.0 / 4.0)
                            * (1.0
                                - z * (1.0 / 5.0)
                                    * (1.0
                                        - z * (1.0 / 6.0)
                                            * (1.0 - z * (1.0 / 7.0) * (1.0 - z * (1.0 / 8.0)))))))
    } else {
        (1.0 - (-z).exp()) / z
    }
}

/// `(z - 1 + e^-z) / z^2`, the same for the distance covered: 1/2 with no
/// drag — the half in `a t^2 / 2`. A series below 0.5 for the same reason as
/// [`phi1`], with a first omitted term of `z^8/10!`.
pub fn phi2(z: f32) -> f32 {
    if z < 0.5 {
        // 1/2 - z/6 + z^2/24 - z^3/120 + ...
        (1.0 / 2.0)
            * (1.0
                - z * (1.0 / 3.0)
                    * (1.0
                        - z * (1.0 / 4.0)
                            * (1.0
                                - z * (1.0 / 5.0)
                                    * (1.0
                                        - z * (1.0 / 6.0)
                                            * (1.0
                                                - z * (1.0 / 7.0)
                                                    * (1.0
                                                        - z * (1.0 / 8.0)
                                                            * (1.0 - z * (1.0 / 9.0))))))))
    } else {
        (z - 1.0 + (-z).exp()) / (z * z)
    }
}

/// Advances a position and velocity by `dt` under a constant acceleration
/// `acc` and a drag of `drag` per second, exactly.
///
/// The equation of motion `v' = acc - drag * v` is linear, so it has a
/// closed-form solution over a step and there is no reason to approximate
/// it:
///
/// ```text
/// v(dt) = v e^-z + acc dt phi1(z)
/// x(dt) = x + v dt phi1(z) + acc dt^2 phi2(z)        z = drag dt
/// ```
///
/// With no drag this is `x + v dt + acc dt^2 / 2`, so a particle under
/// gravity alone lies on its parabola at every step whatever the step is;
/// with drag the velocity lands on `acc / drag`, the terminal velocity, and
/// stays there instead of oscillating around it as explicit Euler does when
/// `drag * dt` is large. Forces that vary in space — a vortex, an attractor,
/// turbulence — are sampled at the start of the step and held, which is
/// first order in `dt`.
///
/// `drag * dt` is capped at [`DRAG_LIMIT`], which also catches the NaN of
/// an overflowed drag over a zero step: either way the particle is treated
/// as stopped dead, and its position and velocity stay numbers.
pub fn integrate(x: Vector3, v: Vector3, acc: Vector3, drag: f32, dt: f32) -> (Vector3, Vector3) {
    let mut z = drag * dt;
    if z.is_nan() || z >= DRAG_LIMIT {
        z = DRAG_LIMIT;
    }
    let decay = (-z).exp();
    let f1 = dt * phi1(z);
    let f2 = dt * dt * phi2(z);
    (x + v * f1 + acc * f2, v * decay + acc * f1)
}

/// The most drag a step can carry, as `drag * dt`: 1e18. Past about 90 the
/// velocity has already decayed to nothing an `f32` can hold, so the cap
/// changes no result; what it prevents is `phi2` dividing infinity by
/// infinity when quadratic drag meets an absurd speed. Its square, 1e36,
/// still fits an `f32`.
pub const DRAG_LIMIT: f32 = 1e18;

/// `v` scaled to length 1, or zero when it is too short to have a direction.
pub fn unit(v: Vector3) -> Vector3 {
    let len = v.length();
    if len > 1e-12 {
        Vector3::new(v.x / len, v.y / len, v.z / len)
    } else {
        Vector3::ZERO
    }
}

/// Two unit vectors that with the unit vector `n` make a right-handed
/// frame `(t, b, n)`.
///
/// Duff et al., "Building an Orthonormal Basis, Revisited" (2017): no
/// branches on which axis `n` is near and no square roots, and accurate for
/// every `n` including the poles. Only ever run on an effect's constants,
/// never per particle — the GPU back end bakes the result into the shader.
pub fn basis(n: Vector3) -> (Vector3, Vector3) {
    let sign = 1.0f32.copysign(n.z);
    let a = -1.0 / (sign + n.z);
    let b = n.x * n.y * a;
    (
        Vector3::new(1.0 + sign * n.x * n.x * a, sign * b, -sign * n.x),
        Vector3::new(b, sign + n.y * n.y * a, -n.y),
    )
}

/// The acceleration of a vortex about the line through `center` along the
/// unit vector `axis`: `strength` times the offset from the axis, turned a
/// quarter of the way round it, less `pull` times that offset.
pub fn vortex(x: Vector3, center: Vector3, axis: Vector3, strength: f32, pull: f32) -> Vector3 {
    let r = x - center;
    let radial = r - axis * axis.dot(r);
    axis.cross(radial) * strength - radial * pull
}

/// The acceleration toward `position`, the same size at every distance.
/// `soft2` is the softening length squared.
pub fn attract_constant(x: Vector3, position: Vector3, strength: f32, soft2: f32) -> Vector3 {
    let d = position - x;
    let r2 = (d.dot(d) + soft2).max(1e-12);
    d * (strength / r2.sqrt())
}

/// The acceleration toward `position`, falling off as distance squared.
pub fn attract_inverse_square(x: Vector3, position: Vector3, strength: f32, soft2: f32) -> Vector3 {
    let d = position - x;
    let r2 = (d.dot(d) + soft2).max(1e-12);
    d * (strength / (r2 * r2.sqrt()))
}

/// How far each octave's sample point is shifted along every axis from the
/// one before, so the layers do not line up at the origin.
pub const OCTAVE_SHIFT: f32 = 17.0;

/// The most octaves turbulence sums. Each costs 24 lattice hashes per
/// particle per step, and a fifth would add a thirty-second of the first's
/// strength at sixteen times its frequency — below what a particle can show.
pub const MAX_OCTAVES: u32 = 4;

/// The acceleration of curl-noise turbulence at `x` and time `time`: the
/// field drifts by `scroll` per second and is summed over `octaves` layers,
/// each twice the frequency and half the strength of the last. More than
/// [`MAX_OCTAVES`] are not summed, so a count that was never validated
/// cannot turn one particle into billions of noise lookups.
pub fn turbulence(
    x: Vector3,
    time: f32,
    strength: f32,
    frequency: f32,
    octaves: u32,
    scroll: Vector3,
) -> Vector3 {
    let q = (x + scroll * time) * frequency;
    let mut acc = Vector3::ZERO;
    let mut scale = 1.0f32;
    let mut gain = strength;
    for octave in 0..octaves.min(MAX_OCTAVES) {
        let shift = OCTAVE_SHIFT * octave as f32;
        acc = acc + curl(q * scale + Vector3::new(shift, shift, shift)) * gain;
        scale *= 2.0;
        gain *= 0.5;
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    #[test]
    fn the_phi_functions_match_their_definitions_in_f64() {
        let mut z = 1e-7f64;
        while z < 80.0 {
            let p1 = -(-z).exp_m1() / z;
            // z - 1 + e^-z without the cancellation: z + expm1(-z).
            let p2 = (z + (-z).exp_m1()) / (z * z);
            let p2 = if z < 1e-4 { 0.5 - z / 6.0 } else { p2 };
            assert!((phi1(z as f32) as f64 - p1).abs() < 5e-7 * p1, "phi1({z})");
            assert!((phi2(z as f32) as f64 - p2).abs() < 2e-6 * p2, "phi2({z})");
            z *= 1.07;
        }
        assert_eq!(phi1(0.0), 1.0);
        assert_eq!(phi2(0.0), 0.5);
    }

    #[test]
    fn integrate_solves_the_drag_equation() {
        // Ground truth: the same ODE by classical Runge-Kutta in f64 with
        // 4000 substeps.
        let mut rng = Rng::new(2);
        for _ in 0..200 {
            let v3 =
                |r: &mut Rng, s: f32| Vector3::new(r.range(-s, s), r.range(-s, s), r.range(-s, s));
            let (x, v, a) = (v3(&mut rng, 5.0), v3(&mut rng, 10.0), v3(&mut rng, 20.0));
            let drag = if rng.chance(0.2) {
                0.0
            } else {
                rng.range(0.0, 6.0)
            };
            let dt = rng.range(0.001, 0.5);
            let (xn, vn) = integrate(x, v, a, drag, dt);
            let arr = |q: Vector3| [q.x as f64, q.y as f64, q.z as f64];
            let (xt, vt) = rk4(arr(x), arr(v), arr(a), drag as f64, dt as f64);
            for k in 0..3 {
                assert!(
                    (arr(xn)[k] - xt[k]).abs() < 2e-5,
                    "position {k}: {} vs {}",
                    arr(xn)[k],
                    xt[k]
                );
                assert!(
                    (arr(vn)[k] - vt[k]).abs() < 2e-5,
                    "velocity {k}: {} vs {}",
                    arr(vn)[k],
                    vt[k]
                );
            }
        }
    }

    fn rk4(
        mut x: [f64; 3],
        mut v: [f64; 3],
        a: [f64; 3],
        drag: f64,
        dt: f64,
    ) -> ([f64; 3], [f64; 3]) {
        let n = 4000;
        let h = dt / n as f64;
        for _ in 0..n {
            for k in 0..3 {
                let f = |v: f64| a[k] - drag * v;
                let k1 = f(v[k]);
                let k2 = f(v[k] + 0.5 * h * k1);
                let k3 = f(v[k] + 0.5 * h * k2);
                let k4 = f(v[k] + h * k3);
                // The position's increments are the velocities at the same stages.
                let (l1, l2, l3, l4) = (
                    v[k],
                    v[k] + 0.5 * h * k1,
                    v[k] + 0.5 * h * k2,
                    v[k] + h * k3,
                );
                x[k] += h / 6.0 * (l1 + 2.0 * l2 + 2.0 * l3 + l4);
                v[k] += h / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
            }
        }
        (x, v)
    }

    #[test]
    fn a_basis_is_orthonormal_and_right_handed() {
        let mut rng = Rng::new(4);
        let mut axes: Vec<Vector3> = (0..500).map(|_| rng.on_sphere()).collect();
        axes.extend([
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::RIGHT,
            Vector3::UP,
        ]);
        for n in axes {
            let (t, b) = basis(n);
            assert!((t.length() - 1.0).abs() < 1e-5 && (b.length() - 1.0).abs() < 1e-5);
            assert!(t.dot(b).abs() < 1e-5 && t.dot(n).abs() < 1e-5 && b.dot(n).abs() < 1e-5);
            assert!((t.cross(b) - n).length() < 1e-5, "handedness at {n:?}");
        }
    }

    #[test]
    fn a_vortex_turns_about_its_axis() {
        let axis = Vector3::new(0.0, 1.0, 0.0);
        // At +x, anticlockwise seen from +y is toward -z.
        let a = vortex(Vector3::new(2.0, 5.0, 0.0), Vector3::ZERO, axis, 3.0, 0.0);
        assert!((a - Vector3::new(0.0, 0.0, -6.0)).length() < 1e-6);
        // Pull alone points back at the axis and ignores height.
        let a = vortex(Vector3::new(2.0, 5.0, 0.0), Vector3::ZERO, axis, 0.0, 4.0);
        assert!((a - Vector3::new(-8.0, 0.0, 0.0)).length() < 1e-6);
    }

    #[test]
    fn attractors_follow_their_falloff() {
        let at = Vector3::new(1.0, 2.0, 3.0);
        let dir = Vector3::new(2.0, -1.0, 2.0) * (1.0 / 3.0);
        for d in [0.5f32, 1.0, 4.0, 30.0] {
            let x = at - dir * d;
            let c = attract_constant(x, at, 7.0, 0.0);
            let i = attract_inverse_square(x, at, 7.0, 0.0);
            assert!((c - dir * 7.0).length() < 1e-4);
            assert!((i - dir * (7.0 / (d * d))).length() < 1e-4 * (1.0 + 7.0 / (d * d)));
        }
        // At the point itself softening keeps both finite, and zero.
        assert_eq!(attract_inverse_square(at, at, 7.0, 0.01), Vector3::ZERO);
        assert_eq!(attract_constant(at, at, 7.0, 0.0), Vector3::ZERO);
    }

    #[test]
    fn turbulence_octaves_are_what_they_say() {
        let x = Vector3::new(0.3, 1.7, -2.2);
        let scroll = Vector3::new(1.0, 0.0, 0.5);
        let q = (x + scroll * 2.0) * 0.8;
        let one = turbulence(x, 2.0, 3.0, 0.8, 1, scroll);
        assert!((one - curl(q) * 3.0).length() < 1e-6);
        let two = turbulence(x, 2.0, 3.0, 0.8, 2, scroll);
        let second = curl(q * 2.0 + Vector3::new(17.0, 17.0, 17.0)) * 1.5;
        assert!((two - (one + second)).length() < 1e-5);
    }
}
