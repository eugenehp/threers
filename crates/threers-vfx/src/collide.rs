//! Collisions: keeping a particle on its side of a plane or a sphere.
//!
//! Each is the CPU's copy of a WGSL function of the same name with a `vfx_`
//! prefix; see [`kernel`](crate::kernel) for how the two are held together.

use crate::kernel::unit;
use crate::particle::Particle;
use threers_math::Vector3;

/// How a contact answers; what [`Collision`](crate::Collision) holds besides
/// its shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Response {
    pub restitution: f32,
    pub friction: f32,
    pub radius_scale: f32,
    pub kill: bool,
}

/// The velocity after meeting a surface whose unit normal `n` points to the
/// side the particle is allowed on.
///
/// Only a velocity going into the surface is changed: the part along the
/// normal is turned round and scaled by `restitution`, the part along the
/// surface loses `friction` of itself. A particle already leaving is left
/// alone, or one resting on a floor would be thrown back into it.
pub fn bounce(v: Vector3, n: Vector3, restitution: f32, friction: f32) -> Vector3 {
    let vn = v.dot(n);
    if vn >= 0.0 {
        return v;
    }
    let tangent = v - n * vn;
    tangent * (1.0 - friction) - n * (vn * restitution)
}

/// Keeps a particle on the positive side of the plane `dot(n, x) + c = 0`,
/// `n` of unit length.
///
/// The test is on where the step ended, and that is enough: the forbidden
/// side is a half-space, so a particle that started on the allowed side and
/// crossed is on the forbidden side now, however fast it went. It is put
/// back on the surface along the normal.
pub fn collide_plane(mut p: Particle, n: Vector3, c: f32, r: Response) -> Particle {
    let d = n.dot(p.position) + c - p.size * r.radius_scale;
    if d < 0.0 {
        p.position = p.position - n * d;
        p.velocity = bounce(p.velocity, n, r.restitution, r.friction);
        if r.kill {
            p.tag = 0;
        }
    }
    p
}

/// Keeps a particle outside a sphere. `x0` is where the step began.
///
/// A sphere is finite, so looking only at where the step ended would let a
/// fast particle start on one side and end on the other. The whole segment
/// from `x0` is tested instead: if its closest approach to the centre is
/// inside the sphere (grown by the particle's radius), the particle is put
/// where the segment first enters, and bounced there. The rest of the step's
/// motion is given up.
pub fn collide_sphere(
    mut p: Particle,
    x0: Vector3,
    center: Vector3,
    radius: f32,
    r: Response,
) -> Particle {
    let reach = radius + p.size * r.radius_scale;
    let d = p.position - x0;
    let m = x0 - center;
    let a = d.dot(d).max(1e-20);
    let b = m.dot(d);
    let nearest = m + d * (-b / a).clamp(0.0, 1.0);
    if nearest.dot(nearest) < reach * reach {
        let c = m.dot(m) - reach * reach;
        let mut t = 0.0;
        if c > 0.0 {
            // Started outside: the smaller root of |m + d t| = reach.
            t = ((-b - (b * b - a * c).max(0.0).sqrt()) / a).clamp(0.0, 1.0);
        }
        let mut n = unit(m + d * t);
        if n.dot(n) == 0.0 {
            // Dead centre: every direction is out, so pick one.
            n = Vector3::new(0.0, 1.0, 0.0);
        }
        p.position = center + n * reach;
        p.velocity = bounce(p.velocity, n, r.restitution, r.friction);
        if r.kill {
            p.tag = 0;
        }
    }
    p
}

/// Keeps a particle inside a sphere. Outside is all of space but a ball, so
/// like the plane this only needs where the step ended.
pub fn contain_sphere(mut p: Particle, center: Vector3, radius: f32, r: Response) -> Particle {
    let reach = (radius - p.size * r.radius_scale).max(0.0);
    let m = p.position - center;
    if m.dot(m) > reach * reach {
        let n = unit(m);
        p.position = center + n * reach;
        p.velocity = bounce(p.velocity, -n, r.restitution, r.friction);
        if r.kill {
            p.tag = 0;
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use threers_math::Rng;

    const BOUNCY: Response = Response {
        restitution: 1.0,
        friction: 0.0,
        radius_scale: 0.0,
        kill: false,
    };

    fn particle(position: Vector3, velocity: Vector3, size: f32) -> Particle {
        Particle {
            position,
            velocity,
            size,
            base_size: size,
            lifetime: 1.0,
            tag: 1,
            ..Particle::DEAD
        }
    }

    #[test]
    fn a_perfect_bounce_mirrors_the_velocity() {
        let n = Vector3::new(0.0, 1.0, 0.0);
        let v = bounce(Vector3::new(3.0, -4.0, 1.0), n, 1.0, 0.0);
        assert_eq!(v, Vector3::new(3.0, 4.0, 1.0));
        // Half restitution halves the rebound, full friction stops the slide.
        let v = bounce(Vector3::new(3.0, -4.0, 1.0), n, 0.5, 1.0);
        assert_eq!(v, Vector3::new(0.0, 2.0, 0.0));
        // Already leaving: untouched.
        let v = Vector3::new(3.0, 4.0, 1.0);
        assert_eq!(bounce(v, n, 0.5, 1.0), v);
    }

    #[test]
    fn a_plane_puts_a_ball_back_on_its_surface() {
        let n = Vector3::new(0.6, 0.8, 0.0);
        let r = Response {
            radius_scale: 0.5,
            ..BOUNCY
        };
        let p = collide_plane(particle(n * -3.0, n * -1.0, 2.0), n, -1.0, r);
        // Distance to the plane is now the ball's radius, 1.
        assert!((n.dot(p.position) - 1.0 - 1.0).abs() < 1e-5);
        assert!((p.velocity - n).length() < 1e-6);
        // On the allowed side nothing happens.
        let q = particle(n * 5.0, n * -1.0, 2.0);
        assert_eq!(collide_plane(q, n, -1.0, r), q);
    }

    #[test]
    fn nothing_tunnels_through_a_sphere() {
        // Random fast segments: whenever the true segment touches the ball
        // the particle must end on its surface, and otherwise be left alone.
        // Truth is a dense sampling of the segment in f64.
        let mut rng = Rng::new(31);
        let center = Vector3::new(1.0, -2.0, 0.5);
        let radius = 1.5f32;
        let (mut hits, mut misses) = (0, 0);
        for _ in 0..4000 {
            let x0 = center + rng.on_sphere() * rng.range(radius * 1.01, 8.0);
            let x1 = center + rng.on_sphere() * rng.range(radius * 1.01, 8.0);
            let mut closest = f64::INFINITY;
            for i in 0..=2000 {
                let q = x0.lerp(x1, i as f32 / 2000.0);
                closest = closest.min((q - center).length() as f64);
            }
            let p = collide_sphere(particle(x1, x1 - x0, 0.0), x0, center, radius, BOUNCY);
            if closest < radius as f64 - 1e-3 {
                hits += 1;
                assert!(((p.position - center).length() - radius).abs() < 1e-4);
                // It is where the segment first met the sphere: on the segment.
                let along = (p.position - x0).cross(x1 - x0).length() / (x1 - x0).length();
                assert!(along < 1e-3, "off the path by {along}");
                // Bounced back out: no longer heading in.
                assert!(p.velocity.dot(p.position - center) >= -1e-4);
            } else if closest > radius as f64 + 1e-3 {
                misses += 1;
                assert_eq!(p.position, x1);
            }
        }
        assert!(hits > 300 && misses > 300, "{hits} hits, {misses} misses");
    }

    #[test]
    fn a_container_keeps_a_ball_inside() {
        let center = Vector3::new(0.0, 1.0, 0.0);
        let r = Response {
            radius_scale: 0.5,
            ..BOUNCY
        };
        let out = Vector3::new(0.0, 0.0, 1.0);
        let p = contain_sphere(particle(center + out * 9.0, out * 2.0, 1.0), center, 4.0, r);
        assert!((p.position - (center + out * 3.5)).length() < 1e-5);
        assert!((p.velocity - out * -2.0).length() < 1e-6);
        let q = particle(center + out * 3.0, out * 2.0, 1.0);
        assert_eq!(contain_sphere(q, center, 4.0, r), q);
    }

    #[test]
    fn kill_colliders_kill_only_on_contact() {
        let n = Vector3::new(0.0, 1.0, 0.0);
        let r = Response {
            kill: true,
            ..BOUNCY
        };
        assert!(!collide_plane(particle(n * -1.0, Vector3::ZERO, 0.0), n, 0.0, r).is_alive());
        assert!(collide_plane(particle(n, Vector3::ZERO, 0.0), n, 0.0, r).is_alive());
    }
}
