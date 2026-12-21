//! Meshlet level of detail on a scene's meshes (`meshlet` feature).
//!
//! An [`Lod`](crate::core::Lod) swaps a whole object at set distances. A
//! [`MeshletLod`] cuts the mesh into small patches at many levels of detail and
//! each frame picks, patch by patch, the coarsest that is within a given error
//! on screen: a terrain is fine underfoot and coarse at the horizon, in one
//! mesh and without cracks. The hierarchy and its error bounds are the
//! [`threers-meshlet`](https://docs.rs/threers-meshlet) crate's.
//!
//! It works with every renderer and material, because what comes out is an
//! ordinary index into the mesh's own vertices. Only the index is uploaded when
//! the choice changes ([`BufferGeometry::swap_index`]).
//!
//! ```
//! use threers::meshlet_lod::{MeshletLod, BuildConfig};
//! use threers::prelude::*;
//!
//! let ground = PlaneGeometry::with_segments(100.0, 100.0, 64, 64);
//! let mut lod = MeshletLod::build(&ground, &BuildConfig::default())?;
//! let mut scene = Scene::new();
//! let id = scene.add(Object3D::mesh(Mesh::new(
//!     ground,
//!     Material::Basic(BasicMaterial::new(Color::WHITE)),
//! )));
//! let mut camera = PerspectiveCamera::new(60.0, 1.0, 0.1, 1000.0);
//! camera.position = Vector3::new(0.0, 0.0, 50.0);
//!
//! // Each frame, for a view 1080 pixels high:
//! scene.update_world();
//! lod.update(&mut scene, id, &camera, 1080.0);
//! # Ok::<(), threers::meshlet_lod::LodError>(())
//! ```

use crate::cameras::Camera;
use crate::core::{BufferGeometry, ObjectId, ObjectKind};
use crate::math::{Matrix4, Vector3};
use crate::scene::Scene;
use std::fmt;
use std::sync::Arc;

pub use threers_meshlet::{BuildConfig, BuildError, BuildStats, MeshletMesh};
use threers_meshlet::{MeshInput, Projection, View};

/// Why a geometry could not be given levels of detail.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum LodError {
    /// No `position` attribute.
    NoPositions,
    /// The geometry has material groups or a draw range, which are spans of an
    /// index that is about to be replaced.
    Grouped,
    /// It has morph targets, which move the vertices the errors were measured on.
    Morphed,
    /// The mesh itself was refused.
    Build(BuildError),
}

impl fmt::Display for LodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPositions => f.write_str("the geometry has no positions"),
            Self::Grouped => f.write_str("the geometry has groups or a draw range"),
            Self::Morphed => f.write_str("the geometry has morph targets"),
            Self::Build(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LodError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Build(e) => Some(e),
            _ => None,
        }
    }
}

impl From<BuildError> for LodError {
    fn from(e: BuildError) -> Self {
        Self::Build(e)
    }
}

/// One mesh's levels of detail, and the choice made for one view. See the
/// [module docs](self).
#[derive(Debug, Clone)]
pub struct MeshletLod {
    mesh: MeshletMesh,
    vertices: usize,
    cut: Vec<u32>,
    triangles: usize,
    /// The largest error to leave on screen, in pixels. Default 1, at which the
    /// coarser mesh cannot be told from the full one.
    pub threshold: f32,
}

impl MeshletLod {
    /// Cut up a geometry. This takes about 0.2 s per 1,000 triangles in a debug
    /// build and far less in release: do it while loading, off the main thread.
    pub fn build(geometry: &BufferGeometry, config: &BuildConfig) -> Result<Self, LodError> {
        let positions: Vec<[f32; 3]> = geometry
            .positions()
            .ok_or(LodError::NoPositions)?
            .map(|p| [p.x, p.y, p.z])
            .collect();
        let whole = geometry.draw_span(None) == Some((0, geometry.draw_count() as u32));
        if !geometry.groups.is_empty() || !whole {
            return Err(LodError::Grouped);
        }
        if geometry.morph_target_count() > 0 {
            return Err(LodError::Morphed);
        }
        let indices = match &geometry.index {
            Some(index) => index.clone(),
            None => (0..positions.len() as u32).collect(),
        };
        let mesh = MeshletMesh::build(&MeshInput::new(&positions, &indices), config)?;
        Ok(Self {
            mesh,
            vertices: positions.len(),
            cut: Vec::new(),
            triangles: 0,
            threshold: 1.0,
        })
    }

    /// The hierarchy.
    pub fn meshlets(&self) -> &MeshletMesh {
        &self.mesh
    }

    /// How many triangles the last choice draws.
    pub fn triangles(&self) -> usize {
        self.triangles
    }

    /// Choose for a camera looking at a view `height` pixels high, and give the
    /// object's mesh the index that draws the choice. World matrices must be
    /// current. Whether the index changed.
    ///
    /// The object is the mesh this was built from, or one with the same
    /// vertices. Anything else is left alone. A geometry shared with other
    /// objects is copied the first time, so that they keep theirs.
    pub fn update(
        &mut self,
        scene: &mut Scene,
        object: ObjectId,
        camera: &dyn Camera,
        height: f32,
    ) -> bool {
        let Some(node) = scene.get_mut(object) else {
            return false;
        };
        let view = self.view(&node.matrix_world, camera, height);
        let ObjectKind::Mesh(mesh) = &mut node.kind else {
            return false;
        };
        let vertices = mesh.geometry.get_attribute("position").map(|p| p.count());
        if vertices != Some(self.vertices) {
            return false;
        }
        let cut = self.mesh.select(&view);
        if cut == self.cut {
            return false;
        }
        let indices = self.mesh.indices(&cut);
        self.triangles = indices.len() / 3;
        self.cut = cut;
        Arc::make_mut(&mut mesh.geometry).swap_index(indices);
        true
    }

    /// The camera as the mesh's own space has it.
    fn view(&self, world: &Matrix4, camera: &dyn Camera, height: f32) -> View {
        let e = &world.elements;
        let axis = |i: usize| Vector3::new(e[i], e[i + 1], e[i + 2]).length();
        let (x, y, z) = (axis(0), axis(4), axis(8));
        // A stretched mesh has its errors stretched by as much as the longest
        // axis and its distances by as little as the shortest.
        let (least, most) = (x.min(y).min(z).max(1e-12), x.max(y).max(z));
        let eye = camera.position().apply_matrix4(&world.invert());
        let p = camera.projection_matrix().elements;
        let pixels = 0.5 * height * p[5].abs();
        let projection = if p[15] == 0.0 {
            Projection::Perspective {
                scale: pixels * most / least,
                near: camera.near_far().0 / most,
            }
        } else {
            Projection::Orthographic {
                scale: pixels * most,
            }
        };
        View {
            eye,
            projection,
            threshold: self.threshold,
        }
    }
}
