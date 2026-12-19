//! What a build can be told.

use crate::error::BuildError;

/// The knobs of a build. The defaults are the ones the rest of the engine
/// assumes; change them to trade build time, memory and culling granularity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuildConfig {
    /// Most vertices in a meshlet: 3 to 256, since a micro-index is a byte.
    /// 64 keeps a meshlet's vertices within what one mesh-shader invocation
    /// group can emit on every current GPU.
    pub max_vertices: usize,
    /// Most triangles in a meshlet, at least 1. 124 is the largest count for
    /// which the micro-indices and a 4-byte header fit in 376 bytes, a size
    /// several GPUs' mesh-shader paths are tuned for.
    pub max_triangles: usize,
    /// Meshlets simplified together, at least 2. More per group means less
    /// locked rim per triangle — so smaller errors for the same triangle
    /// count, markedly so from 4 to 8 — but more triangles swapped at once
    /// whenever the level of detail changes.
    pub group_size: usize,
    /// The fraction of a group's triangles to aim for when simplifying it,
    /// strictly between 0 and 1.
    pub simplify_ratio: f32,
    /// Of a group's vertices that are free to go — those not on its rim — the
    /// fraction that one round must leave in place, from 0 to below 1.
    ///
    /// A group's rim is locked, so all of the halving has to come out of its
    /// inside; where the rim is long for the area, halving the triangles
    /// would mean stripping the inside bare, and what is left is triangles
    /// stretched from rim to rim with whatever shape the inside had ironed
    /// flat. Such a group is simplified by less than `simplify_ratio` asks
    /// (and gets its turn again at the next level, with a different rim).
    /// At 0.3 the largest error of a level is a third to a fifth of what it
    /// is at 0, for a hierarchy a few percent bigger.
    pub min_free_kept: f32,
    /// A group whose simplification keeps more than this fraction of its
    /// triangles is not worth a level of hierarchy and is put back to be
    /// regrouped. Between `simplify_ratio` and 1.
    pub max_kept: f32,
    /// How much a meshlet prefers triangles that face the way it already
    /// does when it grows, from 0 (not at all). Higher gives narrower normal
    /// cones and so more backface culling, for slightly less compact shapes.
    pub cone_weight: f32,
    /// Keep the mesh's open boundary exactly as it is at every level. Off by
    /// default: the boundary is then simplified along itself like any other
    /// feature. Turn it on for a mesh that must meet another mesh along its
    /// boundary — tiles of a terrain, say — at the cost of the boundary
    /// never getting coarser.
    pub lock_border: bool,
    /// The most rounds of simplification. A safety stop; a mesh of 2ⁿ
    /// meshlets needs about n.
    pub max_levels: u32,
    /// Worker threads for the groups of a level; 0 picks one per core, and
    /// no more than 256 are started whatever is asked. The result does not
    /// depend on this.
    pub threads: usize,
}

impl Default for BuildConfig {
    fn default() -> Self {
        Self {
            max_vertices: 64,
            max_triangles: 124,
            group_size: 4,
            simplify_ratio: 0.5,
            min_free_kept: 0.3,
            max_kept: 0.85,
            cone_weight: 0.25,
            lock_border: false,
            max_levels: 64,
            threads: 0,
        }
    }
}

impl BuildConfig {
    pub(crate) fn validate(&self) -> Result<(), BuildError> {
        let bad = |field| Err(BuildError::InvalidConfig { field });
        if !(3..=256).contains(&self.max_vertices) {
            return bad("max_vertices");
        }
        if self.max_triangles == 0 || self.max_triangles > u32::MAX as usize / 3 {
            return bad("max_triangles");
        }
        if self.group_size < 2 {
            return bad("group_size");
        }
        if !(self.simplify_ratio > 0.0 && self.simplify_ratio < 1.0) {
            return bad("simplify_ratio");
        }
        if !(self.min_free_kept >= 0.0 && self.min_free_kept < 1.0) {
            return bad("min_free_kept");
        }
        if !(self.max_kept >= self.simplify_ratio && self.max_kept < 1.0) {
            return bad("max_kept");
        }
        if !(self.cone_weight >= 0.0 && self.cone_weight.is_finite()) {
            return bad("cone_weight");
        }
        Ok(())
    }
}
