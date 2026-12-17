//! Passive forces MuJoCo computes each step that this engine's world does
//! not: the medium (`<option density viscosity wind>`), by either of
//! MuJoCo's two fluid models, and gravity compensation (`gravcomp`). Applied
//! by [`SpawnedRobot::step_fixed`].

use super::SpawnedRobot;
use crate::body::BodyId;
use crate::world::World;
use threers::loaders::robot::{GeomShape, Inertial, Pose, RobotModel};
use threers::math::{Quaternion, Vector3};

/// What a model body needs for its passive forces, in its rigid body's frame.
#[derive(Debug, Clone)]
pub(super) struct PassiveBody {
    body: BodyId,
    /// Its centre of mass and principal axes.
    frame: Pose,
    mass: f32,
    /// Its fluid model, if the medium is anything.
    fluid: Option<Fluid>,
    gravcomp: f32,
}

#[derive(Debug, Clone)]
enum Fluid {
    /// MuJoCo's default: the box with the body's principal inertia.
    InertiaBox { size: [f32; 3] },
    /// `fluidshape="ellipsoid"` on any of its geoms: one ellipsoid per
    /// geom, each in its own frame.
    Ellipsoids(Vec<FluidGeom>),
}

#[derive(Debug, Clone)]
struct FluidGeom {
    frame: Pose,
    semiaxes: [f32; 3],
    /// Blunt drag, slender drag, angular drag, Kutta lift, Magnus lift.
    coef: [f32; 5],
    virtual_mass: [f32; 3],
    virtual_inertia: [f32; 3],
}

/// A symmetric 3 × 3 matrix's eigenvalues and the rotation whose columns are
/// its eigenvectors, by Jacobi sweeps.
fn symmetric_eigen(t: [f32; 6]) -> ([f32; 3], Quaternion) {
    let [xx, yy, zz, xy, xz, yz] = t.map(f64::from);
    let mut a = [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]];
    let mut v = [[1.0f64, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..32 {
        let off = a[0][1].abs() + a[0][2].abs() + a[1][2].abs();
        if off < 1e-14 {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-18 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let (c, s) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
            for row in &mut a {
                let (akp, akq) = (row[p], row[q]);
                row[p] = c * akp - s * akq;
                row[q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in &mut v {
                let (vp, vq) = (row[p], row[q]);
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    let col = |k: usize| Vector3::new(v[0][k] as f32, v[1][k] as f32, v[2][k] as f32);
    let (x, y) = (col(0), col(1));
    // Right-handed: z from x and y.
    let z = x.cross(y);
    (
        [a[0][0] as f32, a[1][1] as f32, a[2][2] as f32],
        super::scene::from_axes(x, y, z),
    )
}

/// MuJoCo's `GetAddedMassKappa`: ∫₀^∞ dx dy dz / √((dx²+l)³ (dy²+l) (dz²+l)) dl
/// by 15-point Gauss–Kronrod.
fn added_mass_kappa(dx: f64, dy: f64, dz: f64) -> f64 {
    const W: [f64; 15] = [
        0.01146766, 0.03154605, 0.05239501, 0.07032663, 0.08450236, 0.09517529, 0.10221647,
        0.10474107, 0.10221647, 0.09517529, 0.08450236, 0.07032663, 0.05239501, 0.03154605,
        0.01146766,
    ];
    const L: [f64; 15] = [
        7.865151709349917e-08,
        1.7347976913907274e-05,
        0.0003548008144506193,
        0.002846636252924549,
        0.014094260903596077,
        0.053063261727396636,
        0.17041978741317773,
        0.5,
        1.4036301548686991,
        3.9353484827022642,
        11.644841677041734,
        39.53187807410903,
        177.5711362220801,
        1429.4772912937397,
        54087.416549217705,
    ];
    const D: [f64; 15] = [
        5.538677720489877e-05,
        0.002080868285293228,
        0.016514126520723166,
        0.07261900344370877,
        0.23985243401862602,
        0.6868318249020725,
        1.8551129519182894,
        5.0,
        14.060031152313941,
        43.28941239611009,
        156.58546376397112,
        747.9826085305024,
        5827.4042950027115,
        116754.0197944512,
        25482945.327264845,
    ];
    let (ix, iy, iz) = (1.0 / (dx * dx), 1.0 / (dy * dy), 1.0 / (dz * dz));
    let scale = (dx * dx * dx * dy * dz).powf(0.4);
    let mut kappa = 0.0;
    for i in 0..15 {
        let l = scale * L[i];
        let denom = (1.0 + l * ix) * ((1.0 + l * ix) * (1.0 + l * iy) * (1.0 + l * iz)).sqrt();
        kappa += scale * D[i] / denom * W[i];
    }
    kappa * ix
}

/// MuJoCo's `SetFluidCoefs`: the virtual mass and inertia of an ellipsoid.
fn virtual_mass_and_inertia(s: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let (m, i) = virtual_mass_and_inertia_f64(s.map(f64::from));
    (m.map(|x| x as f32), i.map(|x| x as f32))
}

/// The same in double precision, for the joint-space engine.
pub(crate) fn virtual_mass_and_inertia_f64(s: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let [dx, dy, dz] = s;
    let volume = 4.0 / 3.0 * std::f64::consts::PI * dx * dy * dz;
    let (kx, ky, kz) = (
        added_mass_kappa(dx, dy, dz),
        added_mass_kappa(dy, dz, dx),
        added_mass_kappa(dz, dx, dy),
    );
    let eps = 1e-14;
    let p2 = |v: f64| v * v;
    let fac = |a: f64, b: f64, ka: f64, kb: f64| {
        p2(a * a - b * b) * (kb - ka).abs()
            / (2.0 * (a * a - b * b) + (a * a + b * b) * (ka - kb))
                .abs()
                .max(eps)
    };
    let mass = [kx, ky, kz].map(|k| volume * k / (2.0 - k).max(eps));
    let inertia = [
        fac(dy, dz, ky, kz),
        fac(dz, dx, kz, kx),
        fac(dx, dy, kx, ky),
    ]
    .map(|f| volume * f / 5.0);
    (mass, inertia)
}

/// MuJoCo's semi-axes of a geom's equivalent ellipsoid, and the frame they
/// lie in relative to the geom's (capsules and cylinders along Z, as the
/// model has them).
fn semiaxes(shape: &GeomShape) -> Option<[f32; 3]> {
    Some(match shape {
        GeomShape::Sphere { radius } => [*radius; 3],
        GeomShape::Capsule {
            radius,
            half_length,
        } => [*radius, *radius, half_length + radius],
        GeomShape::Cylinder {
            radius,
            half_length,
        } => [*radius, *radius, *half_length],
        GeomShape::Box { half_extents: h } => [h.x, h.y, h.z],
        GeomShape::Ellipsoid { radii } => [radii.x, radii.y, radii.z],
        _ => return None,
    })
}

/// The inertia-box model's force and torque, in the body's principal frame,
/// from its local angular and linear velocity (wind taken off).
fn inertia_box(
    size: [f32; 3],
    w: Vector3,
    v: Vector3,
    density: f32,
    viscosity: f32,
) -> (Vector3, Vector3) {
    let [b0, b1, b2] = size;
    let (mut torque, mut force) = (Vector3::ZERO, Vector3::ZERO);
    if viscosity > 0.0 {
        let diam = (b0 + b1 + b2) / 3.0;
        torque = w * (-std::f32::consts::PI * diam * diam * diam * viscosity);
        force = v * (-3.0 * std::f32::consts::PI * diam * viscosity);
    }
    if density > 0.0 {
        force.x -= 0.5 * density * b1 * b2 * v.x.abs() * v.x;
        force.y -= 0.5 * density * b0 * b2 * v.y.abs() * v.y;
        force.z -= 0.5 * density * b0 * b1 * v.z.abs() * v.z;
        let p4 = |x: f32| x * x * x * x;
        torque.x -= density * b0 * (p4(b1) + p4(b2)) * w.x.abs() * w.x / 64.0;
        torque.y -= density * b1 * (p4(b0) + p4(b2)) * w.y.abs() * w.y / 64.0;
        torque.z -= density * b2 * (p4(b0) + p4(b1)) * w.z.abs() * w.z / 64.0;
    }
    (force, torque)
}

/// The ellipsoid model's force and torque on one geom, in its frame:
/// MuJoCo's added-mass, Magnus, Kutta and drag terms.
fn ellipsoid(
    g: &FluidGeom,
    w: Vector3,
    v: Vector3,
    density: f32,
    viscosity: f32,
) -> (Vector3, Vector3) {
    use std::f32::consts::PI;
    let [blunt, slender, angular, kutta, magnus] = g.coef;
    let s = g.semiaxes;
    // Added mass (no acceleration term, as MuJoCo).
    let lin_mom = Vector3::new(
        g.virtual_mass[0] * v.x,
        g.virtual_mass[1] * v.y,
        g.virtual_mass[2] * v.z,
    ) * density;
    let ang_mom = Vector3::new(
        g.virtual_inertia[0] * w.x,
        g.virtual_inertia[1] * w.y,
        g.virtual_inertia[2] * w.z,
    ) * density;
    let mut force = lin_mom.cross(w);
    let mut torque = lin_mom.cross(v) + ang_mom.cross(w);

    let volume = 4.0 / 3.0 * PI * s[0] * s[1] * s[2];
    let d_max = s[0].max(s[1]).max(s[2]);
    let d_min = s[0].min(s[1]).min(s[2]);
    let d_mid = s[0] + s[1] + s[2] - d_max - d_min;
    let a_max = PI * d_max * d_mid;
    let magnus_force = w.cross(v) * (magnus * density * volume);
    let p2 = |x: f32| x * x;
    let p4 = |x: f32| p2(x) * p2(x);
    let proj_denom =
        p4(s[1] * s[2]) * p2(v.x) + p4(s[2] * s[0]) * p2(v.y) + p4(s[0] * s[1]) * p2(v.z);
    let proj_num = p2(s[1] * s[2] * v.x) + p2(s[2] * s[0] * v.y) + p2(s[0] * s[1] * v.z);
    let a_proj = PI * (proj_denom / proj_num.max(f32::MIN_POSITIVE)).sqrt();
    let norm = Vector3::new(
        p2(s[1] * s[2]) * v.x,
        p2(s[2] * s[0]) * v.y,
        p2(s[0] * s[1]) * v.z,
    );
    let cos_alpha = proj_num / (v.length() * proj_denom).max(f32::MIN_POSITIVE);
    let kutta_circ = norm.cross(v) * (kutta * density * cos_alpha * a_proj);
    let kutta_force = kutta_circ.cross(v);
    let eq_d = 2.0 / 3.0 * (s[0] + s[1] + s[2]);
    let lin_visc_force = 3.0 * PI * eq_d;
    let lin_visc_torque = PI * eq_d * eq_d * eq_d;
    let i_max = 8.0 / 15.0 * PI * d_mid * p4(d_max);
    let moment = |dir: usize| {
        let (d0, d1, d2) = (s[dir], s[(dir + 1) % 3], s[(dir + 2) % 3]);
        8.0 / 15.0 * PI * d0 * p4(d1.max(d2))
    };
    let ii = [moment(0), moment(1), moment(2)];
    let mom_visc = Vector3::new(
        w.x * (angular * ii[0] + slender * (i_max - ii[0])),
        w.y * (angular * ii[1] + slender * (i_max - ii[1])),
        w.z * (angular * ii[2] + slender * (i_max - ii[2])),
    );
    let drag_lin = viscosity * lin_visc_force
        + density * v.length() * (a_proj * blunt + slender * (a_max - a_proj));
    let drag_ang = viscosity * lin_visc_torque + density * mom_visc.length();
    torque = torque - w * drag_ang;
    force = force + magnus_force + kutta_force - v * drag_lin;
    (force, torque)
}

impl SpawnedRobot {
    /// Each model body's mass, centre and principal axes — from its
    /// `<inertial>`, or the colliders it owns — and its fluid model.
    pub(super) fn prepare_passive(&mut self, model: &RobotModel, world: &World) {
        let opt = &model.options;
        let medium = opt.density > 0.0 || opt.viscosity > 0.0;
        self.wind = self.frames.base().transform_vector(opt.wind);
        self.passive.clear();
        for (i, b) in model.bodies.iter().enumerate() {
            if !medium && b.gravcomp == 0.0 {
                continue;
            }
            let Some((id, local)) = self.frames.model_body(i) else {
                continue;
            };
            let Some(rigid) = world.body(id) else {
                continue;
            };
            if !rigid.is_dynamic() {
                continue;
            }
            let (mass, center, tensor) = match b.inertial {
                Some(m) if m.mass > 0.0 => (
                    m.mass,
                    local.transform_point(m.center),
                    Inertial::rotate_tensor(m.inertia, local.rotation),
                ),
                _ => {
                    // From the colliders this body owns on its rigid body.
                    let owners = self.frames.collider_owners_of(id);
                    let mut total = crate::shape::MassProperties::ZERO;
                    for (k, c) in rigid.colliders().iter().enumerate() {
                        if owners.get(k) == Some(&i) {
                            total = total.merged(&c.mass_properties());
                        }
                    }
                    let m = total.inertia.m;
                    (
                        total.mass,
                        total.center_of_mass,
                        [m[0], m[4], m[8], m[1], m[2], m[5]],
                    )
                }
            };
            if mass <= 0.0 {
                continue;
            }
            let (principal, axes) = symmetric_eigen(tensor);
            let fluid = medium.then(|| {
                let geoms: Vec<FluidGeom> = b
                    .geoms
                    .iter()
                    .filter_map(|g| {
                        let coef = g.fluid?;
                        let semiaxes = semiaxes(&g.shape)?;
                        let (virtual_mass, virtual_inertia) = virtual_mass_and_inertia(semiaxes);
                        Some(FluidGeom {
                            frame: local.compose(&g.pose),
                            semiaxes,
                            coef,
                            virtual_mass,
                            virtual_inertia,
                        })
                    })
                    .collect();
                if geoms.is_empty() {
                    // MuJoCo's equivalent box: sides from the principal inertia.
                    let side = |a: f32, b: f32, c: f32| {
                        ((b + c - a).max(f32::MIN_POSITIVE) / mass * 6.0).sqrt()
                    };
                    let [p0, p1, p2] = principal;
                    Fluid::InertiaBox {
                        size: [side(p0, p1, p2), side(p1, p0, p2), side(p2, p0, p1)],
                    }
                } else {
                    Fluid::Ellipsoids(geoms)
                }
            });
            self.passive.push(PassiveBody {
                body: id,
                frame: Pose::new(center, axes),
                mass,
                fluid,
                gravcomp: b.gravcomp,
            });
        }
    }

    /// Apply this step's passive forces.
    pub(super) fn apply_passive(&self, world: &mut World) {
        self.apply_flex_forces(world);
        let gravity = world.gravity;
        let (density, viscosity) = (self.options.density, self.options.viscosity);
        for p in &self.passive {
            let Some(b) = world.body(p.body) else {
                continue;
            };
            if b.is_sleeping() {
                continue;
            }
            let carrier = Pose::new(b.translation(), b.rotation());
            let mut wrenches: Vec<(Vector3, Vector3, Vector3)> = Vec::new();
            if p.gravcomp != 0.0 {
                wrenches.push((
                    carrier.transform_point(p.frame.position),
                    gravity * (-p.gravcomp * p.mass),
                    Vector3::ZERO,
                ));
            }
            let spin = b.angular_velocity;
            let mut fluid_at = |frame: Pose, f: &dyn Fn(Vector3, Vector3) -> (Vector3, Vector3)| {
                let at = carrier.compose(&frame);
                let into = at.rotation.conjugate();
                let w = spin.apply_quaternion(into);
                let v = (b.velocity_at_point(at.position) - self.wind).apply_quaternion(into);
                let (force, torque) = f(w, v);
                wrenches.push((
                    at.position,
                    force.apply_quaternion(at.rotation),
                    torque.apply_quaternion(at.rotation),
                ));
            };
            match &p.fluid {
                Some(Fluid::InertiaBox { size }) => {
                    let size = *size;
                    fluid_at(p.frame, &|w, v| inertia_box(size, w, v, density, viscosity));
                }
                Some(Fluid::Ellipsoids(geoms)) => {
                    for g in geoms {
                        fluid_at(g.frame, &|w, v| ellipsoid(g, w, v, density, viscosity));
                    }
                }
                None => {}
            }
            if let Some(b) = world.body_mut(p.body) {
                for (at, force, torque) in wrenches {
                    b.add_force_at_point(force, at);
                    b.add_torque(torque);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eigen_of_a_turned_tensor() {
        // diag(1, 2, 3) turned 30° about Z.
        let q =
            Quaternion::from_axis_angle(Vector3::new(0.0, 0.0, 1.0), std::f32::consts::FRAC_PI_6);
        let t = Inertial::rotate_tensor([1.0, 2.0, 3.0, 0.0, 0.0, 0.0], q);
        let (mut values, axes) = symmetric_eigen(t);
        values.sort_by(f32::total_cmp);
        assert!(
            (values[0] - 1.0).abs() < 1e-4
                && (values[1] - 2.0).abs() < 1e-4
                && (values[2] - 3.0).abs() < 1e-4
        );
        // Each axis is an eigenvector: I·a = λ·a.
        let (vals, _) = symmetric_eigen(t);
        for (k, &l) in vals.iter().enumerate() {
            let a = [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ][k]
                .apply_quaternion(axes);
            let ia = Vector3::new(
                t[0] * a.x + t[3] * a.y + t[4] * a.z,
                t[3] * a.x + t[1] * a.y + t[5] * a.z,
                t[4] * a.x + t[5] * a.y + t[2] * a.z,
            );
            assert!((ia - a * l).length() < 1e-4, "{k}: {ia:?} vs {:?}", a * l);
        }
    }

    /// A sphere's added mass is half the displaced fluid's (κ = 2/3), its
    /// virtual inertia nothing.
    #[test]
    fn sphere_added_mass() {
        let (m, i) = virtual_mass_and_inertia([1.0, 1.0, 1.0]);
        let volume = 4.0 / 3.0 * std::f32::consts::PI;
        for k in 0..3 {
            assert!((m[k] - 0.5 * volume).abs() < 1e-3 * volume, "{m:?}");
            assert!(i[k].abs() < 1e-4, "{i:?}");
        }
    }

    /// The inertia box of a cube's inertia is the cube.
    #[test]
    fn inertia_box_of_a_cube() {
        // A 2 kg cube 0.4 m on a side: I = m s² / 6.
        let i = 2.0 * 0.16 / 6.0;
        let side = |a: f32, b: f32, c: f32| ((b + c - a) / 2.0 * 6.0f32).sqrt();
        assert!((side(i, i, i) - 0.4).abs() < 1e-5);
        // Quadratic drag on it falling at 3 m/s: ½ ρ A v².
        let (f, _) = inertia_box(
            [0.4; 3],
            Vector3::ZERO,
            Vector3::new(0.0, 0.0, -3.0),
            1.2,
            0.0,
        );
        assert!((f.z - 0.5 * 1.2 * 0.16 * 9.0).abs() < 1e-4, "{f:?}");
        // Unequal sides: each axis meets the face across it.
        let size = [0.1, 0.2, 0.3];
        for (axis, area) in [(0, 0.2 * 0.3), (1, 0.1 * 0.3), (2, 0.1 * 0.2)] {
            let mut v = [0.0f32; 3];
            v[axis] = 2.0;
            let (f, t) = inertia_box(
                size,
                Vector3::ZERO,
                Vector3::new(v[0], v[1], v[2]),
                1.0,
                0.0,
            );
            let along = [f.x, f.y, f.z][axis];
            assert!((along + 0.5 * area * 4.0).abs() < 1e-6, "{axis}: {f:?}");
            assert_eq!(t, Vector3::ZERO);
        }
        // Spinning about X: ρ b0 (b1⁴ + b2⁴) ω² / 64.
        let (_, t) = inertia_box(size, Vector3::new(3.0, 0.0, 0.0), Vector3::ZERO, 1.0, 0.0);
        assert!(
            (t.x + 0.1 * (0.2f32.powi(4) + 0.3f32.powi(4)) * 9.0 / 64.0).abs() < 1e-7,
            "{t:?}"
        );
    }
}
