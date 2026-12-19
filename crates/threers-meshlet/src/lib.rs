//! Meshlets and a cluster LOD hierarchy for threers: virtual geometry built
//! on the CPU, and the cut of it a view needs. See the README for an example.
//!
//! A mesh of millions of triangles cannot be drawn whole every frame, and a
//! handful of hand-made levels of detail switch all at once, visibly, for
//! the near and the far end of the same object alike. The answer this crate
//! builds is the one Nanite made familiar:
//!
//! 1. **Meshlets.** The mesh is cut into small patches — at most 64 vertices
//!    and 124 triangles each — compact enough that each can be culled as a
//!    unit by its bounding sphere and its cone of normals.
//! 2. **A hierarchy of them.** Neighbouring meshlets are grouped four at a
//!    time, each group is simplified towards half its triangles *without
//!    moving its rim*, and the result is cut into meshlets again; then the same is
//!    done to those, with different groups, until one meshlet is left.
//!    Because a group's rim never moves, either version of the group fits
//!    its surroundings, and the choice can be made patch by patch.
//! 3. **A cut.** Each meshlet records how far it is from the source surface
//!    and how far its coarser replacement is. A view draws exactly the
//!    meshlets whose own error it cannot see and whose replacement's error
//!    it could: [`View::draws`], a test on one meshlet's record alone, so it
//!    can run on the GPU for all of them at once.
//!
//! [`MeshletMesh::build`] does the first two; [`MeshletMesh::select`] is the
//! third on the CPU. The result is flat arrays ([`Meshlet`] records, vertex
//! data, byte-sized micro-indices) that can be uploaded as they are.
//!
//! Two things the errors here are, which are easy to assume otherwise:
//!
//! * They are **distances between surfaces, measured**, not the quadric
//!   error the simplifier steers by: the largest distance found, sampling
//!   both ways, between a group before and after simplification, summed up
//!   the hierarchy so that it bounds the distance to the *source* surface.
//!   They are in world units, and sampled — close to, not proven to be, an
//!   upper bound.
//! * They are **monotonic by construction**: a coarser meshlet's error is
//!   never smaller than that of anything it replaces, from any viewpoint.
//!   Selection is only correct because of that, so it is enforced when the
//!   hierarchy is built rather than hoped for.

mod adjacency;
mod bounds;
mod build;
mod cluster;
mod config;
mod deviation;
mod error;
mod group;
mod input;
mod layout;
mod local;
mod quadric;
mod select;
mod simplify;
mod v3;

pub use config::BuildConfig;
pub use error::BuildError;
pub use input::{MeshInput, VertexAttributes};
pub use layout::{BuildStats, Meshlet, MeshletMesh, MESHLET_WORDS};
pub use select::{LodBounds, Projection, View};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;
