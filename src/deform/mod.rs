//! One mesh shaped by another: wrapped onto it, held inside it, or pressed
//! against it.
//!
//! - [`Wrap`] binds a mesh to a surface, so that it follows as the surface
//!   deforms: clothes on a body, a detailed mesh on a plain one that is
//!   simulated or rigged in its place.
//! - [`Cage`] binds points to a closed mesh round them, and moves them as
//!   the cage's corners are moved: a few handles to reshape a whole model,
//!   smoothly and without weights.
//! - [`shrink_wrap`] moves a mesh's vertices onto another mesh.
//!
//! All of them take and give geometry in one shared space, and work on
//! positions: recompute normals afterwards if the shape changed much.
//!
//! ```
//! use threers::deform::Wrap;
//! use threers::{BufferAttribute, SphereGeometry};
//!
//! let body = SphereGeometry::new(1.0, 24, 16);
//! let shirt = SphereGeometry::new(1.05, 48, 32);
//! let wrap = Wrap::bind(&body, &shirt)?;
//!
//! // The body swells; the shirt keeps its distance from it.
//! let mut bigger = body.clone();
//! let places: Vec<f32> = bigger.get_attribute("position").unwrap().array.iter().map(|c| c * 2.0).collect();
//! bigger.set_attribute("position", BufferAttribute::new(places, 3));
//! let worn = wrap.apply(&bigger, &shirt)?;
//! let p = worn.positions().unwrap().next().unwrap();
//! assert!((p.length() - 2.1).abs() < 0.02);
//! # Ok::<(), threers::deform::DeformError>(())
//! ```

mod cage;
mod shrink;
mod wrap;

pub use cage::Cage;
pub use shrink::{shrink_wrap, ShrinkWrap};
pub use wrap::Wrap;

use crate::core::{BufferAttribute, BufferGeometry};
use crate::math::Vector3;

/// Why a mesh could not be bound or deformed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeformError(pub String);

impl std::fmt::Display for DeformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DeformError {}

fn fail<T>(m: impl Into<String>) -> Result<T, DeformError> {
    Err(DeformError(m.into()))
}

fn places(geometry: &BufferGeometry) -> Result<Vec<Vector3>, DeformError> {
    let Some(all) = geometry.positions() else {
        return fail("the mesh has no positions");
    };
    let all: Vec<Vector3> = all.collect();
    if all.iter().any(|p| !p.length_sq().is_finite()) {
        return fail("the mesh has a place that is no number");
    }
    Ok(all)
}

fn with_places(geometry: &BufferGeometry, all: &[Vector3]) -> BufferGeometry {
    let mut out = geometry.clone();
    let flat: Vec<f32> = all.iter().flat_map(|p| p.to_array()).collect();
    out.set_attribute("position", BufferAttribute::new(flat, 3));
    out
}

fn unit(v: Vector3) -> Option<Vector3> {
    let l = v.length();
    (l > 1e-20 && l.is_finite()).then(|| v * (1.0 / l))
}

#[cfg(test)]
mod tests;
