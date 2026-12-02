//! Math primitives for threers: vectors, matrices, quaternions, colours,
//! bounds, rays and planes, colour scales and ramps, Delaunay and Voronoi,
//! geographic coordinates and tone mapping. Mirrors three.js's math module.
//!
//! Beyond three.js: [`polygon_ops`], booleans, offsets and simplification of
//! polygons in integer coordinates, exact to the point, and [`std_sort`],
//! C++'s `std::sort` in libc++'s order for results that must match a C++
//! program's.
//!
//! No dependencies. `threers` re-exports all of it as `threers::math`, so
//! code written against that path does not change; depend on this crate
//! directly for the math alone.

mod box2;
mod box3;
mod color;
mod color_ramp;
mod color_scale;
mod color_schemes;
mod color_space;
mod cylindrical;
mod density;
pub mod ellipse;
pub mod easing;
mod euler;
/// A flame's flicker and sway, shared by everything near a flame, and a
/// flicker at a given frequency.
pub mod flicker;
pub mod float;
mod frustum;
pub mod geo;
/// Planar geometry in `f64`: segments, arcs, Bézier curves, polylines,
/// outlines of rounded shapes, hatching and a static spatial index.
pub mod geom2;
mod line3;
mod matrix3;
mod matrix4;
mod plane;
pub mod polygon_ops;
pub mod precision;
mod quaternion;
mod ray;
mod rng;
mod scale;
mod treemap;
mod sphere;
mod spherical;
pub mod srgb;
pub mod std_sort;
/// ACES 1.0's SDR output transform, held to OpenColorIO's.
pub mod aces;
pub mod tone_mapping;
mod triangle;
mod triangulate;
mod vector2;
mod vector3;
mod vector4;

pub use box2::Box2;
pub use box3::Box3;
pub use color::Color;
pub use color_ramp::{ColorRamp, Palette, RampSpace, SchemeKind};
pub use color_scale::{ColorScale, ScaleKind};
pub use color_space::{ColorParseError, ColorSpace};
pub use cylindrical::Cylindrical;
pub use density::{kde, silverman};
pub use euler::{Euler, EulerOrder};
pub use frustum::Frustum;
pub use line3::Line3;
pub use matrix3::Matrix3;
pub use matrix4::Matrix4;
pub use plane::Plane;
pub use quaternion::Quaternion;
#[doc(hidden)]
pub use ray::intersect_triangle_f64;
pub use ray::Ray;
pub use rng::Rng;
pub use scale::{
    inverse_lerp, lerp, map_range, map_range_clamped, smootherstep, smoothstep, tick_decimals,
    tick_step, ticks, ScaleBand, ScaleLinear, ScaleLog, ScalePow,
};
pub use sphere::Sphere;
pub use treemap::squarify;
pub use spherical::Spherical;
pub use tone_mapping::{AgxLook, ToneMapping};
pub use triangle::Triangle;
#[doc(hidden)]
pub use triangulate::open_ring;
pub use triangulate::{convex_hull, convex_hull_i64, delaunay, polygon_points, voronoi_cells};
pub use vector2::Vector2;
pub use vector3::Vector3;
pub use vector4::Vector4;
