//! The mesh a build starts from, checked and welded.
//!
//! Two vertices at the same point are one place on the surface even when they
//! carry different normals or texture coordinates, and every decision about
//! what is adjacent to what — which triangles share an edge, where the open
//! boundary runs, which vertices two groups have in common — has to be made
//! about places, not about vertex records. So the build keeps two names for
//! each corner of each triangle: the vertex index the caller gave (called a
//! *wedge* in the rest of the crate, which is what the output refers to and
//! what carries the attributes), and a *position id* shared by every vertex
//! whose three coordinates are bit-for-bit equal (`-0.0` counted as `0.0`).

use crate::error::BuildError;

/// An indexed triangle mesh, borrowed.
#[derive(Debug, Clone, Copy)]
pub struct MeshInput<'a> {
    /// One position per vertex.
    pub positions: &'a [[f32; 3]],
    /// Three vertex indices per triangle, counter-clockwise seen from outside.
    pub indices: &'a [u32],
    /// Anything else a vertex carries, to be carried through.
    pub attributes: Option<VertexAttributes<'a>>,
}

/// Per-vertex data other than position: `stride` floats for each vertex, in
/// vertex order. The build never interpolates these. Simplification only
/// ever keeps vertices the source already had, so every vertex of every level
/// of detail owns a row of this buffer exactly as it was given.
#[derive(Debug, Clone, Copy)]
pub struct VertexAttributes<'a> {
    pub data: &'a [f32],
    pub stride: usize,
}

impl<'a> MeshInput<'a> {
    /// A mesh with positions only.
    pub fn new(positions: &'a [[f32; 3]], indices: &'a [u32]) -> Self {
        Self {
            positions,
            indices,
            attributes: None,
        }
    }

    /// The same mesh, with `stride` floats of attributes per vertex.
    pub fn with_attributes(mut self, data: &'a [f32], stride: usize) -> Self {
        self.attributes = Some(VertexAttributes { data, stride });
        self
    }
}

/// The input after checking: triangles by wedge, and each wedge's position id.
pub(crate) struct Soup {
    /// The triangles that have three distinct positions.
    pub tris: Vec<[u32; 3]>,
    /// Position id of every vertex.
    pub pos_of: Vec<u32>,
    pub pos_count: usize,
    /// Triangles left out because two of their corners were the same place.
    pub degenerate: usize,
}

pub(crate) fn check_and_weld(input: &MeshInput<'_>) -> Result<Soup, BuildError> {
    let n = input.positions.len();
    if !input.indices.len().is_multiple_of(3) {
        return Err(BuildError::IndexCount {
            len: input.indices.len(),
        });
    }
    if n >= u32::MAX as usize || input.indices.len() >= u32::MAX as usize {
        return Err(BuildError::TooLarge);
    }
    if let Some(a) = &input.attributes {
        if a.stride == 0 {
            return Err(BuildError::AttributeStride);
        }
        let expected = n.checked_mul(a.stride).ok_or(BuildError::TooLarge)?;
        if a.data.len() != expected {
            return Err(BuildError::AttributeLength {
                expected,
                found: a.data.len(),
            });
        }
    }
    for (at, &index) in input.indices.iter().enumerate() {
        if index as usize >= n {
            return Err(BuildError::IndexOutOfRange {
                at,
                index,
                vertices: n,
            });
        }
        if !input.positions[index as usize]
            .iter()
            .all(|v| v.is_finite())
        {
            return Err(BuildError::NonFinitePosition {
                vertex: index as usize,
            });
        }
    }

    // Weld by sorting on the coordinates' bits: no hashing, so the ids — and
    // with them everything downstream — are the same on every run.
    let key = |v: u32| {
        let p = input.positions[v as usize];
        // Adding zero turns -0.0 into +0.0 and changes nothing else.
        [
            (p[0] + 0.0).to_bits(),
            (p[1] + 0.0).to_bits(),
            (p[2] + 0.0).to_bits(),
        ]
    };
    let mut order: Vec<u32> = (0..n as u32).collect();
    order.sort_unstable_by_key(|&v| (key(v), v));
    let mut pos_of = vec![0u32; n];
    let mut pos_count = 0usize;
    for i in 0..order.len() {
        if i > 0 && key(order[i]) != key(order[i - 1]) {
            pos_count += 1;
        }
        pos_of[order[i] as usize] = pos_count as u32;
    }
    if n > 0 {
        pos_count += 1;
    }

    let mut tris = Vec::with_capacity(input.indices.len() / 3);
    let mut degenerate = 0;
    for t in input.indices.as_chunks::<3>().0 {
        let p = [
            pos_of[t[0] as usize],
            pos_of[t[1] as usize],
            pos_of[t[2] as usize],
        ];
        if p[0] == p[1] || p[1] == p[2] || p[2] == p[0] {
            degenerate += 1;
        } else {
            tris.push([t[0], t[1], t[2]]);
        }
    }
    Ok(Soup {
        tris,
        pos_of,
        pos_count,
        degenerate,
    })
}
