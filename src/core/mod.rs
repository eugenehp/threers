//! Scene-graph and geometry primitives.

mod buffer_attribute;
mod buffer_geometry;
mod clock;
mod derived;
mod flicker;
mod infer_quads;
mod instanced_mesh;
mod layers;
mod line_segments;
mod lod;
mod mesh;
mod object3d;
mod path_trace;
mod points;
mod raycaster;
mod skinning;
mod sprite;

pub use buffer_attribute::BufferAttribute;
pub use buffer_geometry::{BufferGeometry, DrawRange, GeometryGroup};
pub use clock::Clock;
pub use derived::DerivedCache;
pub use infer_quads::DEFAULT_INFER_QUADS_ANGLE;
pub use instanced_mesh::InstancedMesh;
pub use layers::Layers;
pub use line_segments::{LineSegments, LineStrip};
pub use lod::{Lod, LodLevel};
pub use mesh::{mesh_draws, Mesh, MeshDraw};
pub use object3d::{Object3D, ObjectArena, ObjectId, ObjectKind};
pub use path_trace::{
    Decal, DecalProjection, Flakes, LightLinking, PathTraceOptions, RayVisibility, Wear,
};
pub use points::Points;
pub use raycaster::{
    Face, Intersection, RaycastCamera, Raycaster, RaycasterParams, ThresholdParams,
};
pub(crate) use skinning::posed_positions;
#[allow(unused_imports)] // Read by the Metal backend only.
pub(crate) use skinning::MAX_BONES;
pub use skinning::{
    morph_header, morph_uniforms, update_skeletons, BindMode, Bone, Morph, MorphAttributes,
    MorphTarget, MorphTexels, Skeleton, SkinnedMesh, SkinningMode, MAX_MORPH_TARGETS,
};
pub use sprite::Sprite;
