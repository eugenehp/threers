//! The effect description: plain data an editor can build, store and diff.
//!
//! An effect is four lists. *Spawn* modules say when particles are born,
//! *init* modules what a newborn looks like, *update* modules what happens to
//! it each step, and the *render* description how it is drawn. Nothing here
//! simulates anything: [`Simulation`](crate::Simulation) runs a description on
//! the CPU and [`compile`](crate::gpu::compile) turns the same description
//! into a WGSL compute kernel.
//!
//! Positions and velocities are in the effect's own space; whoever draws the
//! particles applies the emitter's transform.

use crate::curve::{Curve, Gradient};
use threers_math::{Box3, Plane, Sphere, Vector3};

/// The most spawn modules one effect may have. The GPU kernel finds a
/// newborn's spawner by walking them one by one, and carries a batch for
/// each in its uniform buffer, so the count is kept to what stays a short
/// walk.
pub const MAX_SPAWNERS: usize = 64;

/// The most particles one effect may hold: 2^24. Storage for the whole
/// capacity is allocated up front, so a limit has to exist somewhere, and
/// past this many a particle's number no longer fits an `f32` exactly,
/// which the GPU kernel relies on when it works out a newborn's age.
pub const MAX_CAPACITY: u32 = 1 << 24;

/// A particle effect.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    /// The most particles alive at once. Storage is allocated for exactly
    /// this many and never grows; a birth with no free slot is dropped.
    pub capacity: u32,
    pub spawn: Vec<Spawn>,
    /// Run once per newborn, in order. Position, lifetime, colour and size
    /// modules overwrite what came before; velocity modules add up.
    pub init: Vec<Init>,
    /// Run every step. See [`Update`] for the order they take effect in.
    pub update: Vec<Update>,
    pub render: Render,
}

impl Default for Effect {
    /// Room for 1024 particles and no modules: nothing is ever born.
    fn default() -> Self {
        Self {
            capacity: 1024,
            spawn: Vec::new(),
            init: Vec::new(),
            update: Vec::new(),
            render: Render::default(),
        }
    }
}

/// When particles are born. Times are seconds since the effect started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spawn {
    /// A steady stream: particle `j` (from 0) is born at
    /// `start + (j + 1) / rate`, whatever the frame rate, so by time `t`
    /// exactly `floor(rate * (t - start))` have been.
    Rate {
        /// Particles per second.
        rate: f32,
        /// When the stream turns on.
        start: f32,
        /// How long it stays on; `None` is forever.
        duration: Option<f32>,
    },
    /// `count` particles at once at `time`, then again every `interval`
    /// seconds.
    Burst {
        time: f32,
        count: u32,
        /// Seconds between repeats. Only read when `cycles` is not 1, and
        /// must be above zero then.
        interval: f32,
        /// How many times the burst fires; 0 is without end.
        cycles: u32,
    },
}

/// What a newborn starts with. Anything no module sets keeps its default:
/// at the origin, at rest, one second to live, opaque white, size 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Init {
    Position(Shape),
    Velocity(Velocity),
    /// Seconds to live, uniform between the two.
    Lifetime {
        min: f32,
        max: f32,
    },
    /// RGBA, one random blend between the two colours (not one per channel,
    /// which would wander off the line between them).
    Color {
        min: [f32; 4],
        max: [f32; 4],
    },
    /// Diameter in world units, uniform between the two.
    Size {
        min: f32,
        max: f32,
    },
}

/// Where a newborn appears. Every shape is a formula sampled uniformly by
/// volume (or area, or length); none needs a mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Point(Vector3),
    /// Between two radii of a sphere. `inner_radius == radius` is the
    /// surface alone, 0 the whole ball.
    Sphere {
        center: Vector3,
        radius: f32,
        inner_radius: f32,
    },
    Box(Box3),
    /// The part of a cone between `near` and `far` from its apex. `angle` is
    /// from the axis to the side, in radians, up to pi (a full sphere).
    Cone {
        apex: Vector3,
        axis: Vector3,
        angle: f32,
        near: f32,
        far: f32,
    },
    /// A flat ring, or a disc when `inner_radius` is 0.
    Disc {
        center: Vector3,
        normal: Vector3,
        radius: f32,
        inner_radius: f32,
    },
    Line {
        start: Vector3,
        end: Vector3,
    },
}

/// A newborn's velocity. Several velocity modules add.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Velocity {
    /// Each component uniform between the two corners; equal corners are a
    /// constant velocity.
    Box { min: Vector3, max: Vector3 },
    /// A direction uniform within `angle` radians of `axis` (pi is every
    /// direction), at a speed uniform between the two.
    Cone {
        axis: Vector3,
        angle: f32,
        speed_min: f32,
        speed_max: f32,
    },
    /// Straight away from `origin` through where the particle was placed.
    /// A particle placed exactly at `origin` has no such direction and gets
    /// nothing. Put this after the position module it reads.
    Radial {
        origin: Vector3,
        speed_min: f32,
        speed_max: f32,
    },
}

/// What happens to a particle each step.
///
/// A step takes effect in four phases, and within a phase in list order:
///
/// 1. Forces and drag — [`Gravity`](Update::Gravity), [`Drag`](Update::Drag),
///    [`Turbulence`](Update::Turbulence), [`Vortex`](Update::Vortex) and
///    [`Attractor`](Update::Attractor) are summed at the step's start and
///    integrated together (see [`kernel::integrate`](crate::kernel::integrate)).
/// 2. [`Collide`](Update::Collide).
/// 3. [`Kill`](Update::Kill).
/// 4. [`ColorOverLife`](Update::ColorOverLife) and
///    [`SizeOverLife`](Update::SizeOverLife).
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// A constant acceleration, in units per second squared.
    Gravity(Vector3),
    /// Deceleration of `(linear + quadratic * speed) * velocity`. Under a
    /// constant acceleration `a` the speed settles where that equals `a`:
    /// at `a / linear` for linear drag alone.
    Drag {
        linear: f32,
        quadratic: f32,
    },
    /// An acceleration that swirls and never converges or spreads: the curl
    /// of a noise field (see [`noise`](crate::noise)).
    Turbulence {
        /// Peak acceleration is of this order.
        strength: f32,
        /// Eddies per world unit.
        frequency: f32,
        /// Layers of detail, 1 to 4; each is twice as fine and half as strong.
        octaves: u32,
        /// How fast the field drifts past, in world units per second.
        scroll: Vector3,
    },
    /// Acceleration around an axis: `strength` times the distance from the
    /// axis, tangentially (anticlockwise seen from the axis' tip), and
    /// `pull` times it toward the axis.
    Vortex {
        center: Vector3,
        axis: Vector3,
        strength: f32,
        pull: f32,
    },
    /// Acceleration toward a point. Negative `strength` repels.
    Attractor {
        position: Vector3,
        strength: f32,
        falloff: Falloff,
        /// Added in quadrature to the distance, so the pull stays finite at
        /// the point itself.
        softening: f32,
    },
    Collide(Collision),
    /// Remove particles inside a volume, or outside it when `invert`.
    Kill {
        volume: Volume,
        invert: bool,
    },
    /// The colour the particle was born with, times this gradient.
    ColorOverLife(Gradient),
    /// The size the particle was born with, times this curve.
    SizeOverLife(Curve),
}

/// How an [`Attractor`](Update::Attractor) weakens with distance `d`, where
/// `r` is `sqrt(d^2 + softening^2)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Falloff {
    /// `strength * d / r`: the same pull everywhere.
    Constant,
    /// `strength * d / r^3`: gravity's.
    InverseSquare,
}

/// A surface particles bounce off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collision {
    pub collider: Collider,
    /// The share of the speed into the surface that comes back out: 0 lands
    /// dead, 1 bounces for ever.
    pub restitution: f32,
    /// The share of the speed along the surface lost at each contact, 0 to 1.
    pub friction: f32,
    /// The particle collides as a ball of radius `size * radius_scale`;
    /// 0 collides its centre, 0.5 its whole billboard.
    pub radius_scale: f32,
    /// Die on contact instead of bouncing.
    pub kill: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Collider {
    /// Particles stay on the side the normal points to. The plane need not
    /// be normalised.
    Plane(Plane),
    /// Particles stay outside the sphere, or inside it when `inside`.
    Sphere { sphere: Sphere, inside: bool },
}

/// A region for [`Update::Kill`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Volume {
    Box(Box3),
    Sphere(Sphere),
    /// Everything behind the plane: the side its normal points away from.
    HalfSpace(Plane),
}

/// How the particles are drawn. [`render`](crate::render) builds the
/// geometry on the CPU; [`gpu::compile_render`](crate::gpu::compile_render)
/// writes a shader that expands billboards and stretched quads on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Render {
    pub mode: RenderMode,
    pub blend: Blend,
    /// Draw far particles first. Needed for `Blend::Alpha` to look right and
    /// irrelevant to `Blend::Additive`, where order cannot be seen.
    pub sorted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum RenderMode {
    /// A square facing the camera, `size` on a side.
    #[default]
    Billboard,
    /// A quad turned to the camera about the direction of travel and
    /// lengthened along it by `speed * velocity_scale`.
    Stretched { velocity_scale: f32 },
    /// One strip through each spawner's particles in birth order, `size`
    /// wide. A particle that died leaves a gap: the strip ends and another
    /// begins.
    Ribbon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Blend {
    /// Light adds: fire, sparks, glows.
    #[default]
    Additive,
    /// Ordinary transparency: smoke, dust.
    Alpha,
}
