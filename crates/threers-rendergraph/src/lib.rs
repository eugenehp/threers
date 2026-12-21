//! A render graph. A frame is written as passes that say what they read and
//! write; the graph runs the ones something needs, gives transient textures
//! whose lives do not overlap the same memory, and times each pass on the GPU.
//!
//! - [`Graph`] declares a frame and [`Runner`] runs it, with wgpu (the `wgpu`
//!   feature, on by default).
//! - [`plan()`] is the part that decides, on plain data, for another back end.
//!
//! Passes run in the order they are declared, always. The graph never moves
//! one: an effect that looks wrong is wrong in the code, not in a schedule.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(feature = "wgpu")]
mod graph;
mod plan;
#[cfg(feature = "wgpu")]
mod runner;
#[cfg(feature = "wgpu")]
mod timer;

#[cfg(feature = "wgpu")]
pub use graph::{Context, Graph, PassBuilder, TextureDesc};
pub use plan::{plan, Access, GraphError, Part, PassNode, Plan, ResourceId, ResourceNode, Use};
#[cfg(feature = "wgpu")]
pub use runner::{PassTime, Report, Runner};

/// The README's example, compiled and run as a test.
#[cfg(all(doctest, feature = "wgpu"))]
#[doc = include_str!("../README.md")]
struct Readme;
