//! Visibility and batching for threers: the CPU reference implementations
//! of what a GPU-driven renderer does to decide what to draw.
//!
//! A frame goes through the pieces in this order:
//!
//! 1. **[`SceneBvh`]** — a bounding volume hierarchy over the objects'
//!    bounds, built by the surface area heuristic and kept current by
//!    refitting, inserting and removing. A frustum query returns exactly
//!    the objects a test of each one alone would.
//! 2. **[`DepthBuffer`] and [`HzbPyramid`]** — the scene's large occluders
//!    are rasterised into a depth buffer, the buffer is reduced to a pyramid
//!    of farthest depths, and each object's bounds are tested against it.
//!    The test is conservative: it may keep an object that is hidden, and
//!    never drops one that has a visible pixel.
//! 3. **[`LodTable`]** — a level of detail for each survivor from its size
//!    on screen, with hysteresis.
//! 4. **[`build_batches`]** — the survivors grouped into instanced draws,
//!    opaque ones front to back and transparent ones back to front.
//!
//! [`OcclusionBuffer`] is step 2 as a renderer runs it: occluders drawn small,
//! and tests that hold at the renderer's own resolution.
//!
//! [`CULL_SHADER`] is steps 1 and 2's tests as a WGSL compute shader that
//! writes indirect draw arguments, and [`cull_reference`] is the same
//! computation here, to hold a GPU's output against.
//!
//! Depth is WebGPU's throughout: 0 at the near plane, 1 at the far plane,
//! as [`threers_math::Matrix4::perspective`] produces. Reversed depth is
//! not supported.

mod batch;
mod bvh;
mod depth;
mod gpu;
mod hzb;
mod lod;
mod occlusion;
mod project;
mod raster;

pub use batch::{
    build_batches, view_depth, Batch, BatchError, BatchKey, Blend, DrawItem, DrawList,
};
pub use bvh::{BvhError, Invariant, ObjectId, Overlap, SceneBvh};
pub use depth::{DepthBuffer, RasterError, MAX_DIMENSION};
pub use gpu::{
    cull_reference, CullError, CullUniforms, DrawIndexedIndirect, ObjectBounds, CULL_ENTRY_POINT,
    CULL_SHADER, CULL_WORKGROUP_SIZE, FLAG_FRUSTUM, FLAG_OCCLUSION,
};
pub use hzb::HzbPyramid;
pub use lod::{LodCamera, LodChoice, LodError, LodTable};
pub use occlusion::{Faces, OcclusionBuffer};
pub use project::{project_box, project_sphere, Projection, ScreenBounds};

/// The README's example, compiled and run as a test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctest;
