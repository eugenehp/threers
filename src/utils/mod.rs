//! Helper utilities mirroring three.js's `BufferGeometryUtils` and assorted
//! stand-alone math helpers (centroid, merge, normal/tangent computation).

mod buffer_geometry_utils;

pub mod jpeg_write;
pub mod png;

#[cfg(feature = "jpeg")]
pub mod jpeg;

pub mod parallel;

pub(crate) mod sparse;
pub(crate) mod weld;

pub mod fft;

#[cfg(feature = "captions")]
pub mod contrast;
pub use threers_math::srgb;

mod svg_number;
pub use svg_number::{format_svg_number, push_svg_number};

pub use buffer_geometry_utils::*;

pub mod mesh_check;

pub mod simplify;

pub mod sdf_mesh;
