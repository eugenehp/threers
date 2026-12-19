//! What an effect does to one particle: making it, and moving it on by a
//! step. The CPU simulation is these two functions applied to every slot;
//! the GPU kernel is the same two written out in WGSL for one effect.
//!
//! Every constant a module contributes — a normalised axis, the frame
//! around it, the cosine of a cone's angle — is worked out here by the same
//! helper the WGSL generator calls to bake it into the shader, so the two
//! cannot round a constant differently.

use crate::collide::{collide_plane, collide_sphere, contain_sphere, Response};
use crate::effect::*;
use crate::hash::{particle_key, rand};
use crate::kernel::{
    attract_constant, attract_inverse_square, basis, integrate, turbulence, unit, vortex,
};
use crate::particle::Particle;
use crate::shapes::{cap, in_box, in_disc, mix, shell_radius};
use threers_math::{Plane, Vector3};

/// Random channels set aside for each init module: module `i` draws channels
/// `4i` to `4i + 3` of the particle's key, so adding a module never changes
/// the numbers an earlier one draws.
pub const CHANNELS_PER_MODULE: u32 = 4;

pub(crate) const X: Vector3 = Vector3::new(1.0, 0.0, 0.0);
pub(crate) const Y: Vector3 = Vector3::new(0.0, 1.0, 0.0);
pub(crate) const Z: Vector3 = Vector3::new(0.0, 0.0, 1.0);

/// A unit axis and the two vectors that complete its frame: `(t, b, n)`.
pub(crate) fn frame(axis: Vector3) -> (Vector3, Vector3, Vector3) {
    let n = unit(axis);
    let (t, b) = basis(n);
    (t, b, n)
}

/// A plane with its normal scaled to length 1: `(n, c)` with the signed
/// distance of `x` being `dot(n, x) + c`.
pub(crate) fn unit_plane(p: &Plane) -> (Vector3, f32) {
    let len = p.normal.length();
    (
        unit(p.normal),
        if len > 1e-12 { p.constant / len } else { 0.0 },
    )
}

/// The effect's colliders, in list order.
pub(crate) fn colliders(effect: &Effect) -> impl Iterator<Item = &Collision> {
    effect.update.iter().filter_map(|m| match m {
        Update::Collide(c) => Some(c),
        _ => None,
    })
}

/// How far past a collider's surface a ball of diameter `size` at `x` is:
/// positive on the forbidden side, in world units.
fn breach(c: &Collision, x: Vector3, size: f32) -> f32 {
    let r = size * c.radius_scale;
    match c.collider {
        Collider::Plane(plane) => {
            let (n, d) = unit_plane(&plane);
            r - (n.dot(x) + d)
        }
        Collider::Sphere {
            sphere,
            inside: false,
        } => (sphere.radius + r) - (x - sphere.center).length(),
        Collider::Sphere {
            sphere,
            inside: true,
        } => (x - sphere.center).length() - (sphere.radius - r).max(0.0),
    }
}

/// The deepest [`breach`] among all the effect's colliders. Only asked of
/// effects that have some.
fn worst_breach(effect: &Effect, x: Vector3, size: f32) -> f32 {
    colliders(effect)
        .map(|c| breach(c, x, size))
        .reduce(f32::max)
        .unwrap_or(0.0)
}

/// A breach this small, per unit of `1 + |position|`, is rounding: putting
/// a particle back on a surface lands it within a few ulps of it, on either
/// side. 1e-5 is about a hundred ulps.
pub(crate) const BREACH_TOLERANCE: f32 = 1e-5;

pub(crate) fn response(c: &Collision) -> Response {
    Response {
        restitution: c.restitution,
        friction: c.friction,
        radius_scale: c.radius_scale,
        kill: c.kill,
    }
}

/// The particle that spawn module `spawner` makes as its `index`-th, at the
/// instant of its birth: age zero, not yet moved.
///
/// A pure function of its arguments. The same seed, spawner and index give
/// the same particle on any machine, in any order, on either back end.
pub fn spawn_particle(effect: &Effect, seed: u32, spawner: u32, index: u32) -> Particle {
    let key = particle_key(seed, spawner, index);
    let mut p = Particle {
        lifetime: 1.0,
        base_color: [1.0; 4],
        base_size: 1.0,
        index,
        tag: spawner.wrapping_add(1),
        ..Particle::DEAD
    };
    for (i, module) in effect.init.iter().enumerate() {
        let u = |k: u32| {
            rand(
                key,
                (i as u32).wrapping_mul(CHANNELS_PER_MODULE).wrapping_add(k),
            )
        };
        match *module {
            Init::Position(shape) => {
                p.position = match shape {
                    Shape::Point(at) => at,
                    Shape::Sphere {
                        center,
                        radius,
                        inner_radius,
                    } => {
                        center
                            + cap(X, Y, Z, -1.0, u(0), u(1))
                                * shell_radius(inner_radius, radius, u(2))
                    }
                    Shape::Box(b) => in_box(b.min, b.max, u(0), u(1), u(2)),
                    Shape::Cone {
                        apex,
                        axis,
                        angle,
                        near,
                        far,
                    } => {
                        let (t, b, n) = frame(axis);
                        apex + cap(t, b, n, angle.cos(), u(0), u(1)) * shell_radius(near, far, u(2))
                    }
                    Shape::Disc {
                        center,
                        normal,
                        radius,
                        inner_radius,
                    } => {
                        let (t, b, _) = frame(normal);
                        in_disc(center, t, b, inner_radius, radius, u(0), u(1))
                    }
                    Shape::Line { start, end } => start + (end - start) * u(0),
                };
            }
            Init::Velocity(velocity) => {
                p.velocity = p.velocity
                    + match velocity {
                        Velocity::Box { min, max } => in_box(min, max, u(0), u(1), u(2)),
                        Velocity::Cone {
                            axis,
                            angle,
                            speed_min,
                            speed_max,
                        } => {
                            let (t, b, n) = frame(axis);
                            cap(t, b, n, angle.cos(), u(0), u(1)) * mix(speed_min, speed_max, u(2))
                        }
                        Velocity::Radial {
                            origin,
                            speed_min,
                            speed_max,
                        } => unit(p.position - origin) * mix(speed_min, speed_max, u(0)),
                    };
            }
            Init::Lifetime { min, max } => p.lifetime = mix(min, max, u(0)),
            Init::Color { min, max } => {
                let blend = u(0);
                p.base_color = std::array::from_fn(|k| min[k] + (max[k] - min[k]) * blend);
            }
            Init::Size { min, max } => p.base_size = mix(min, max, u(0)),
        }
    }
    p.color = p.base_color;
    p.size = p.base_size;
    p
}

/// Moves a living particle on by `dt` seconds. `time` is the effect's clock
/// at the *start* of the step, which only drifting turbulence reads.
///
/// The phases are those listed on [`Update`]. A particle whose age reaches
/// its lifetime in this step dies at once and is returned as it was but for
/// its age and tag; the caller frees its slot.
pub fn update_particle(effect: &Effect, mut p: Particle, dt: f32, time: f32) -> Particle {
    let age = p.age + dt;
    p.age = age;
    if age >= p.lifetime {
        p.tag = 0;
        return p;
    }
    let (x0, v0) = (p.position, p.velocity);

    // Forces, all sampled where and when the step starts.
    let mut acc = Vector3::ZERO;
    let mut drag = 0.0f32;
    for module in &effect.update {
        match *module {
            Update::Gravity(g) => acc = acc + g,
            Update::Drag { linear, quadratic } => drag += linear + quadratic * v0.length(),
            Update::Turbulence {
                strength,
                frequency,
                octaves,
                scroll,
            } => {
                acc = acc + turbulence(x0, time, strength, frequency, octaves, scroll);
            }
            Update::Vortex {
                center,
                axis,
                strength,
                pull,
            } => {
                acc = acc + vortex(x0, center, unit(axis), strength, pull);
            }
            Update::Attractor {
                position,
                strength,
                falloff,
                softening,
            } => {
                let soft2 = softening * softening;
                acc = acc
                    + match falloff {
                        Falloff::Constant => attract_constant(x0, position, strength, soft2),
                        Falloff::InverseSquare => {
                            attract_inverse_square(x0, position, strength, soft2)
                        }
                    };
            }
            _ => {}
        }
    }
    let (x1, v1) = integrate(x0, v0, acc, drag, dt);
    p.position = x1;
    p.velocity = v1;

    for module in &effect.update {
        if let Update::Collide(c) = module {
            let r = response(c);
            p = match c.collider {
                Collider::Plane(plane) => {
                    let (n, d) = unit_plane(&plane);
                    collide_plane(p, n, d, r)
                }
                Collider::Sphere {
                    sphere,
                    inside: false,
                } => collide_sphere(p, x0, sphere.center, sphere.radius, r),
                Collider::Sphere {
                    sphere,
                    inside: true,
                } => contain_sphere(p, sphere.center, sphere.radius, r),
            };
        }
    }

    // Each collider alone leaves the particle on its own surface, but that
    // can be behind another's: in the corner between two floors, the second
    // floor's push goes through the first. No particle may end a step
    // through a surface, so if it would, it stays where the step began — a
    // place the last step already cleared — and keeps the bounced velocity.
    // (A particle born inside the colliders has no cleared place to return
    // to; it is left wherever is least deep.)
    if colliders(effect).nth(1).is_some() {
        let after = worst_breach(effect, p.position, p.size);
        if after > BREACH_TOLERANCE * (1.0 + p.position.length())
            && worst_breach(effect, x0, p.size) < after
        {
            p.position = x0;
        }
    }

    for module in &effect.update {
        if let Update::Kill { volume, invert } = module
            && inside(volume, p.position) != *invert
        {
            p.tag = 0;
        }
    }

    let life = (age / p.lifetime).clamp(0.0, 1.0);
    for module in &effect.update {
        match module {
            Update::ColorOverLife(gradient) => {
                let g = gradient.sample(life);
                p.color = std::array::from_fn(|k| p.base_color[k] * g[k]);
            }
            Update::SizeOverLife(curve) => p.size = p.base_size * curve.sample(life),
            _ => {}
        }
    }
    p
}

/// Whether `x` is in a kill volume. Surfaces count as inside for the box and
/// the sphere; the half-space is strictly behind its plane.
fn inside(volume: &Volume, x: Vector3) -> bool {
    match volume {
        Volume::Box(b) => {
            x.x >= b.min.x
                && x.x <= b.max.x
                && x.y >= b.min.y
                && x.y <= b.max.y
                && x.z >= b.min.z
                && x.z <= b.max.z
        }
        Volume::Sphere(s) => {
            let d = x - s.center;
            d.dot(d) <= s.radius * s.radius
        }
        Volume::HalfSpace(plane) => {
            let (n, c) = unit_plane(plane);
            n.dot(x) + c < 0.0
        }
    }
}
