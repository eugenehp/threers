//! Particle effects for threers as module graphs: one description simulated
//! on the CPU or compiled to a WGSL compute kernel. See the README for an
//! example.
//!
//! An [`Effect`] is plain data — lists of spawn, init and update modules and
//! a render description — that an editor can build and store. It runs two
//! ways:
//!
//! - [`Simulation`] steps it on the CPU: deterministic from a seed, columns
//!   of fixed capacity, births timed within the frame so emission does not
//!   depend on the frame rate.
//! - [`gpu::compile`] writes it out as a WGSL compute shader that does the
//!   same to a storage buffer of particles.
//!
//! "The same" is meant literally. A particle's random numbers are a hash of
//! its identity ([`hash`]) rather than draws from a stream, the integrator
//! ([`kernel::integrate`]) is a closed form rather than a scheme whose error
//! depends on the step, and the WGSL carries those formulas operation for
//! operation; the tests run the generated shader's functions in an
//! interpreter and compare them with the CPU's on the same inputs. What the
//! two back ends do not share is which slot a particle lands in, and which
//! births are lost when a frame has more of them than free slots.

/// The README's example, compiled and run with the doc tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub mod collide;
mod curve;
mod effect;
mod error;
pub mod gpu;
pub mod hash;
pub mod kernel;
pub mod noise;
mod particle;
pub mod render;
pub mod schedule;
pub mod shapes;
mod sim;
mod step;
mod store;
mod validate;

pub use curve::{Curve, Gradient};
pub use effect::{
    Blend, Collider, Collision, Effect, Falloff, Init, Render, RenderMode, Shape, Spawn, Update,
    Velocity, Volume, MAX_CAPACITY, MAX_SPAWNERS,
};
pub use error::{EffectError, Problem, Stage, StepError};
pub use particle::Particle;
pub use schedule::{Batch, FramePlan, SpawnClock};
pub use sim::{Simulation, StepReport};
pub use step::{spawn_particle, update_particle, CHANNELS_PER_MODULE};
pub use store::Particles;
