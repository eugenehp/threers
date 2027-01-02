//! Extras — algorithms ported from three.js's `examples/jsm/utils`,
//! `examples/jsm/animation`, etc.

// Candles: a wax body, a wick, a flame (simple or volumetric) and its light.
pub mod candle;
mod ccd_ik;
pub mod cube_uv;
pub(crate) mod marching_cubes;
mod octree;
pub mod pmrem;
pub mod progress;
mod room_environment;
mod simplex_noise;
/// A clear sky from where the sun is, as radiance and as an environment.
pub mod sky;
/// A product photographer's studio: a sweep, softboxes, rigs, flags.
pub mod studio;
mod three_simplex_noise;

#[cfg(test)]
mod pmrem_layers;

pub use ccd_ik::{CcdIkSolver, IkBone};
pub use marching_cubes::MarchingCubes;
pub use octree::Octree;
pub use pmrem::{PmremGenerator, PMREM_MIP_LEVELS};
pub use room_environment::RoomEnvironment;
pub use simplex_noise::SimplexNoise;
pub use three_simplex_noise::ThreeSimplexNoise;
