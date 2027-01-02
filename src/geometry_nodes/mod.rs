//! Geometry nodes, as Blender has them: procedural geometry built by wiring
//! nodes — primitives, Set Position, Extrude Mesh, Distribute Points on
//! Faces, Instance on Points, Curve to Mesh, Store Named Attribute and the
//! rest — with *fields*, lazy per-element values ("the position plus a
//! random offset", "the normal's height above a half") evaluated on
//! whatever geometry and domain the node acts on.
//!
//! Three layers, any of which can be used alone:
//!
//! * [`Geometry`] — Blender's geometry set: a polygon [`Mesh`] with point,
//!   edge, face and corner attributes, a [`PointCloud`], [`Curves`] and
//!   [`Instances`];
//! * [`Field`] — the field expressions, and [`nodes`] — the nodes as plain
//!   functions, for building geometry in Rust;
//! * [`NodeTree`] — nodes by Blender's names wired socket to socket, with a
//!   JSON form, for trees made and edited as data; with node groups, called
//!   by `Group` nodes and run over and over by `Repeat` zones.
//!
//! Fields can read *other* geometry too — Sample Index, Sample Nearest,
//! Geometry Proximity and Raycast ([`sample`]) — and Accumulate Field reads
//! the elements before each one.
//!
//! The result renders through [`Geometry::to_buffer_geometry`] (instances
//! realised) — or keep instances as instances with
//! [`Geometry::instanced_meshes`].
//!
//! Threers is Y-up, so primitives Blender lays in XY lie in XZ here.
//!
//! ```
//! use threers::geometry_nodes::{nodes, Field};
//! // Pebbles on a plane: points scattered over a grid, a little squashed
//! // icosphere on each, every one a different size.
//! let ground = nodes::mesh_grid(4.0, 4.0, 2, 2);
//! let points = nodes::distribute_points_on_faces(&ground, 8.0, None, 1);
//! let pebble = nodes::transform(
//!     &nodes::ico_sphere(0.06, 1),
//!     Default::default(),
//!     Default::default(),
//!     threers::math::Vector3::new(1.0, 0.5, 1.0),
//! );
//! let scale = Field::random_float(0.5, 1.5, 7);
//! let pebbles = nodes::instance_on_points(&points, &true.into(), &pebble, &Field::vector(0.0, 0.0, 0.0), &scale);
//! let geometry = nodes::join(&[ground, nodes::realize_instances(&pebbles)]);
//! assert!(geometry.to_buffer_geometry().get_attribute("position").is_some());
//! ```

pub mod bake;
pub mod curve_types;
pub mod data_tree;
pub mod deform;
/// Knife, loop cut, edge slide and bridge.
pub mod edit;
#[cfg(feature = "ui")]
pub mod editor;
pub mod elements;
pub mod eval;
pub mod expr;
pub mod field;
pub mod field_layers;
pub mod fields_more;
pub mod functions;
pub mod geometry;
pub mod houdini;
pub mod image;
pub mod image_solvers;
pub mod modeling;
pub mod modifier;
pub mod mograph;
pub mod nodes;
pub mod particles;
pub mod pcg;
#[cfg(feature = "render")]
pub mod render;
pub mod sample;
pub mod sdf;
pub mod terrain;
pub mod texture;
pub mod topology;
pub mod tree;
pub mod uv;
pub mod vex;
pub mod volume;
pub mod volume_modules;

pub use bake::BakedFrames;
pub use curve_types::{CurveType, HandleSide, HandleType};
pub use deform::{Axis, FalloffShape};
#[cfg(feature = "ui")]
pub use editor::NodeEditor;
pub use field::{Binary, Compare, Field, FieldContext, RandomKind, Unary};
pub use field_layers::{
    Contour, FieldLayer, FieldList, FreezeMode, LayerBlend, LayerOutput, ObjectMode, RandomMode,
    Remap, Shape, SoundMode, SplineMode, Tint,
};
pub use fields_more::CurveSampleOutput;
pub use geometry::{
    Attributes, Column, Curves, Domain, Geometry, Instances, Mesh, PointCloud, Value,
};
pub use modifier::{GeometryNodesModifier, ModifierInput};
pub use mograph::{Change, ClonerMode, DelayMode};
#[cfg(feature = "render")]
pub use render::{volume_mesh, volume_objects, volume_shadow_casters, VolumeLook};
pub use sample::{AccumulateMode, ProximityOutput, ProximityTarget, RaycastOutput, Statistics};
pub use sdf::SdfOp;
pub use texture::{InputKind, RotateMode, TextureKind, TextureOutput};
pub use tree::{EvalCache, Input, Node, NodeStats, NodeTree, SceneObject, Simulator, Socket};
pub use volume::{GridKind, Volume};

#[cfg(test)]
mod field_layers_tests;
#[cfg(test)]
mod image_solvers_tests;
#[cfg(test)]
mod motion_tests;
#[cfg(test)]
mod parity_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod vex_tests;
#[cfg(test)]
mod volume_modules_tests;
