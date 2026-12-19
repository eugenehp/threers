//! What can be wrong with a mesh or a configuration handed to the build.

use std::fmt;

/// Why a build was refused. Nothing here is recoverable by retrying: each
/// variant names something the caller has to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    /// The index buffer's length is not a multiple of three.
    IndexCount { len: usize },
    /// `indices[at]` names a vertex the position buffer does not have.
    IndexOutOfRange {
        at: usize,
        index: u32,
        vertices: usize,
    },
    /// A position that some triangle uses has a NaN or infinite coordinate.
    NonFinitePosition { vertex: usize },
    /// Attributes were given with a stride of zero.
    AttributeStride,
    /// The attribute buffer does not hold `stride` floats for every vertex.
    AttributeLength { expected: usize, found: usize },
    /// A field of [`BuildConfig`](crate::BuildConfig) is outside the range
    /// its documentation gives.
    InvalidConfig { field: &'static str },
    /// The result would need an offset that does not fit in a `u32`.
    TooLarge,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IndexCount { len } => {
                write!(f, "index buffer holds {len} indices, which is not a multiple of three")
            }
            Self::IndexOutOfRange { at, index, vertices } => write!(
                f,
                "index {index} at position {at} is out of range for {vertices} vertices"
            ),
            Self::NonFinitePosition { vertex } => {
                write!(f, "vertex {vertex} has a position that is not finite")
            }
            Self::AttributeStride => write!(f, "vertex attributes were given a stride of zero"),
            Self::AttributeLength { expected, found } => write!(
                f,
                "attribute buffer holds {found} floats where the vertex count and stride need {expected}"
            ),
            Self::InvalidConfig { field } => {
                write!(f, "build configuration field `{field}` is out of range")
            }
            Self::TooLarge => write!(f, "the meshlet buffers would outgrow 32-bit offsets"),
        }
    }
}

impl std::error::Error for BuildError {}
