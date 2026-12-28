//! What the cloth rests on and wraps round: planes, spheres, capsules,
//! cylinders and rounded boxes, each with a pose that may move from one step
//! to the next. A moving collider carries the cloth it touches along by
//! friction, because friction acts on the motion *relative* to the
//! collider's surface.

use crate::math::{Frame, Vec3};

/// A collider's shape, in its own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// The half-space below the plane through the origin with this normal
    /// (in the collider's frame; the pose places and turns it).
    Plane {
        normal: Vec3,
    },
    Sphere {
        radius: f32,
    },
    /// Round the local Y axis, from `-half_length` to `half_length`.
    Capsule {
        half_length: f32,
        radius: f32,
    },
    /// Round the local Y axis, `half_height` either side, with its edges
    /// rounded by `rounding`.
    Cylinder {
        radius: f32,
        half_height: f32,
        rounding: f32,
    },
    /// Half extents along the local axes; edges rounded by `rounding`.
    Box {
        half: Vec3,
        rounding: f32,
    },
}

impl Shape {
    /// Signed distance and outward normal at a local point.
    pub fn distance(&self, p: Vec3) -> (f32, Vec3) {
        match *self {
            Shape::Plane { normal } => {
                let n = normal.normalize_or_zero();
                (p.dot(n), n)
            }
            Shape::Sphere { radius } => {
                let l = p.length();
                let n = if l > 1e-9 { p / l } else { Vec3::Y };
                (l - radius, n)
            }
            Shape::Capsule {
                half_length,
                radius,
            } => {
                let q = Vec3::new(p.x, p.y - p.y.clamp(-half_length, half_length), p.z);
                let l = q.length();
                let n = if l > 1e-9 { q / l } else { Vec3::X };
                (l - radius, n)
            }
            Shape::Cylinder {
                radius,
                half_height,
                rounding,
            } => {
                let r = (p.x * p.x + p.z * p.z).sqrt();
                let radial = if r > 1e-9 {
                    Vec3::new(p.x / r, 0.0, p.z / r)
                } else {
                    Vec3::X
                };
                let ax = Vec3::new(0.0, p.y.signum(), 0.0);
                // the 2D rounded box in (radial, axial)
                let dx = r - (radius - rounding);
                let dy = p.y.abs() - (half_height - rounding);
                if dx > 0.0 && dy > 0.0 {
                    let l = (dx * dx + dy * dy).sqrt();
                    (l - rounding, (radial * dx + ax * dy) / l)
                } else if dx > dy {
                    (dx - rounding, radial)
                } else {
                    (dy - rounding, ax)
                }
            }
            Shape::Box { half, rounding } => {
                let a = p.abs();
                let q = Vec3::new(
                    a.x - (half.x - rounding),
                    a.y - (half.y - rounding),
                    a.z - (half.z - rounding),
                );
                let sx = if p.x < 0.0 { -1.0 } else { 1.0 };
                let sy = if p.y < 0.0 { -1.0 } else { 1.0 };
                let sz = if p.z < 0.0 { -1.0 } else { 1.0 };
                let out = Vec3::new(q.x.max(0.0), q.y.max(0.0), q.z.max(0.0));
                let lo = out.length();
                if lo > 0.0 {
                    let n = Vec3::new(out.x * sx, out.y * sy, out.z * sz) / lo;
                    (lo - rounding, n)
                } else {
                    // inside: out through the nearest face
                    let m = q.max_elem();
                    let n = if m == q.x {
                        Vec3::new(sx, 0.0, 0.0)
                    } else if m == q.y {
                        Vec3::new(0.0, sy, 0.0)
                    } else {
                        Vec3::new(0.0, 0.0, sz)
                    };
                    (m - rounding, n)
                }
            }
        }
    }
}

/// Where a collider is: a position and a rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub frame: Frame,
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        position: Vec3::ZERO,
        frame: Frame::IDENTITY,
    };

    pub fn at(position: Vec3) -> Pose {
        Pose {
            position,
            frame: Frame::IDENTITY,
        }
    }
    pub fn to_local(&self, p: Vec3) -> Vec3 {
        self.frame.inverse_apply(p - self.position)
    }
    pub fn to_world(&self, p: Vec3) -> Vec3 {
        self.frame.apply(p) + self.position
    }
    pub fn lerp(&self, o: &Pose, t: f32) -> Pose {
        Pose {
            position: self.position.lerp(o.position, t),
            frame: self.frame.lerp(&o.frame, t),
        }
    }
}

/// A shape the cloth collides with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Collider {
    pub shape: Shape,
    /// Where it is now.
    pub pose: Pose,
    /// Where it was at the end of the last step; the cloth sweeps it from
    /// there to `pose` across the step's substeps.
    pub last_pose: Pose,
    /// Its surface's friction coefficient; the cloth's against it is the
    /// geometric mean of this and the fabric's.
    pub friction: f32,
    pub enabled: bool,
}

impl Collider {
    pub fn new(shape: Shape, pose: Pose) -> Collider {
        Collider {
            shape,
            pose,
            last_pose: pose,
            friction: 0.6,
            enabled: true,
        }
    }
    /// The ground: the plane `y = height`, facing up.
    pub fn ground(height: f32) -> Collider {
        Collider::new(
            Shape::Plane { normal: Vec3::Y },
            Pose::at(Vec3::new(0.0, height, 0.0)),
        )
    }
    pub fn sphere(center: Vec3, radius: f32) -> Collider {
        Collider::new(Shape::Sphere { radius }, Pose::at(center))
    }
    pub fn with_friction(mut self, friction: f32) -> Collider {
        self.friction = friction;
        self
    }
    /// Moves it; the cloth sees it travel there over the next step.
    pub fn set_pose(&mut self, pose: Pose) {
        self.pose = pose;
    }
}
