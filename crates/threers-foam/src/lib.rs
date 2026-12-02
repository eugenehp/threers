//! Radiant Foam and editable subsurface scattering on it.

pub mod dataset;
pub mod delaunay;
pub mod foam;
pub mod jade;
pub mod predicates;
pub mod vec;

pub use vec::V3;
#[cfg(feature = "train")]
pub mod train;
