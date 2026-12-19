//! The errors each stage can report. One enum per stage, so a caller matching
//! on a path query does not have to think about voxel grids.

use crate::mesh::PolyId;
use std::fmt;

/// Why a set of polygons cannot be a navigation mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshError {
    /// A vertex has a coordinate that is NaN or infinite.
    NonFiniteVertex { vertex: usize },
    /// A polygon has fewer than three corners.
    TooFewVertices { polygon: usize },
    /// A polygon names a vertex that does not exist.
    VertexOutOfRange { polygon: usize, index: u32 },
    /// A polygon covers no area seen from above, so nothing can stand on it.
    Degenerate { polygon: usize },
    /// A polygon turns inward at a corner. Every query assumes convexity.
    NotConvex { polygon: usize },
    /// Two polygons run along the same edge in the same direction, which
    /// means they overlap or one of them is wound the other way up.
    EdgeSharedTwice { polygon: usize, other: usize },
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NonFiniteVertex { vertex } => write!(f, "vertex {vertex} is not finite"),
            Self::TooFewVertices { polygon } => {
                write!(f, "polygon {polygon} has fewer than three corners")
            }
            Self::VertexOutOfRange { polygon, index } => {
                write!(
                    f,
                    "polygon {polygon} names vertex {index}, which does not exist"
                )
            }
            Self::Degenerate { polygon } => write!(f, "polygon {polygon} covers no area"),
            Self::NotConvex { polygon } => write!(f, "polygon {polygon} is not convex"),
            Self::EdgeSharedTwice { polygon, other } => write!(
                f,
                "polygons {polygon} and {other} run along the same edge in the same direction"
            ),
        }
    }
}

impl std::error::Error for MeshError {}

/// Why a navigation mesh could not be built from level geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BuildError {
    /// A setting is out of range; the text says which and why.
    InvalidConfig(&'static str),
    /// The index list is empty.
    NoTriangles,
    /// The index list's length is not a multiple of three.
    IndexCount(usize),
    /// A triangle names a vertex that does not exist.
    IndexOutOfRange { index: u32, vertices: usize },
    /// A vertex has a coordinate that is NaN or infinite.
    NonFiniteVertex { vertex: usize },
    /// The level's bounds divided by the cell size need more cells than the
    /// builder will allocate.
    GridTooLarge { width: u64, depth: u64, height: u64 },
    /// Nothing an agent of this size could stand on survived the filters.
    NoWalkableSurface,
    /// The polygons came out inconsistent. A bug in the builder if seen.
    Mesh(MeshError),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidConfig(why) => write!(f, "invalid configuration: {why}"),
            Self::NoTriangles => write!(f, "no triangles"),
            Self::IndexCount(n) => write!(f, "{n} indices is not a whole number of triangles"),
            Self::IndexOutOfRange { index, vertices } => {
                write!(f, "index {index} is out of range for {vertices} vertices")
            }
            Self::NonFiniteVertex { vertex } => write!(f, "vertex {vertex} is not finite"),
            Self::GridTooLarge {
                width,
                depth,
                height,
            } => {
                write!(
                    f,
                    "a voxel grid of {width} x {depth} x {height} cells is too large"
                )
            }
            Self::NoWalkableSurface => write!(f, "no walkable surface"),
            Self::Mesh(e) => write!(f, "inconsistent polygons: {e}"),
        }
    }
}

impl std::error::Error for BuildError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Mesh(e) => Some(e),
            _ => None,
        }
    }
}

impl From<MeshError> for BuildError {
    fn from(e: MeshError) -> Self {
        Self::Mesh(e)
    }
}

/// Why a query has no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryError {
    /// A polygon id that this mesh does not have.
    UnknownPolygon(PolyId),
    /// A position with a coordinate that is NaN or infinite.
    NonFinite,
    /// The goal cannot be reached from the start: they are on separate
    /// islands and no off-mesh link joins them.
    Unreachable,
    /// No polygon lies within the snap distance of a position.
    OffMesh,
    /// A polygon path that is empty, or whose consecutive polygons are not
    /// neighbours and not joined by the link it names.
    BrokenPath { step: usize },
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::UnknownPolygon(id) => write!(f, "polygon {} does not exist", id.0),
            Self::NonFinite => write!(f, "position is not finite"),
            Self::Unreachable => write!(f, "the goal cannot be reached from the start"),
            Self::OffMesh => write!(f, "the position is not near the mesh"),
            Self::BrokenPath { step } => write!(f, "polygon path is broken at step {step}"),
        }
    }
}

impl std::error::Error for QueryError {}

/// Why an off-mesh link could not be added.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinkError {
    /// An endpoint, the snap distance or the cost is NaN, infinite or
    /// negative.
    InvalidValue(&'static str),
    /// No polygon lies within the snap distance of the link's start.
    StartOffMesh,
    /// No polygon lies within the snap distance of the link's end.
    EndOffMesh,
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidValue(why) => write!(f, "invalid link: {why}"),
            Self::StartOffMesh => write!(f, "the link's start is not near the mesh"),
            Self::EndOffMesh => write!(f, "the link's end is not near the mesh"),
        }
    }
}

impl std::error::Error for LinkError {}

/// Why a crowd refused an instruction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CrowdError {
    /// An agent id that was never handed out, or whose agent was removed.
    UnknownAgent,
    /// An agent setting is out of range; the text says which.
    InvalidParams(&'static str),
    /// No polygon lies within the snap distance of the position.
    OffMesh,
    /// The path query behind the instruction failed.
    Query(QueryError),
}

impl fmt::Display for CrowdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::UnknownAgent => write!(f, "no such agent"),
            Self::InvalidParams(why) => write!(f, "invalid agent settings: {why}"),
            Self::OffMesh => write!(f, "the position is not near the mesh"),
            Self::Query(e) => write!(f, "path query failed: {e}"),
        }
    }
}

impl std::error::Error for CrowdError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Query(e) => Some(e),
            _ => None,
        }
    }
}

impl From<QueryError> for CrowdError {
    fn from(e: QueryError) -> Self {
        Self::Query(e)
    }
}
