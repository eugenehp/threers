//! The built hierarchy, in the form a GPU reads it.
//!
//! Three flat arrays and one record type. Nothing in them is a pointer or a
//! nested list: a meshlet finds its vertices and triangles by offset, and
//! finds its place in the hierarchy by carrying the two error bounds the
//! selection test compares — so the test needs the meshlet's own record and
//! nothing else.

use crate::select::LodBounds;
use threers_math::{Sphere, Vector3};

/// The size of a [`Meshlet`] in 32-bit words.
pub const MESHLET_WORDS: usize = 28;

/// One meshlet: 28 words of `f32` and `u32`, 112 bytes, with no padding, in
/// the order of the fields below. As a WGSL struct that is five `vec4<f32>`
/// (the last component of the third read as `u32` through `bitcast`),
/// followed by two `f32` and six `u32`.
///
/// All positions are in the mesh's own space.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meshlet {
    /// The smallest sphere around this meshlet's vertices, for frustum and
    /// occlusion culling.
    pub center: [f32; 3],
    pub radius: f32,
    /// The axis of a cone that holds every triangle normal, and the sine of
    /// its half-angle. A zero axis with a cutoff of 1 means the normals
    /// spread too widely for the cone to cull anything.
    pub cone_axis: [f32; 3],
    pub cone_cutoff: f32,
    /// A point behind every triangle's plane, on the cone's axis; see
    /// [`Meshlet::faces_away`].
    pub cone_apex: [f32; 3],
    /// How many rounds of simplification produced this meshlet: 0 for the
    /// source triangles.
    pub lod: u32,
    /// The sphere this meshlet's own error is projected through. It is the
    /// sphere of the group this meshlet was simplified from (so every
    /// meshlet made from that group carries the same one), or the culling
    /// sphere for a meshlet of source triangles.
    pub lod_center: [f32; 3],
    pub lod_radius: f32,
    /// The sphere of the group this meshlet was simplified *into*. It
    /// contains `lod_center`/`lod_radius`. A meshlet that was never
    /// simplified further repeats its own sphere here.
    pub parent_center: [f32; 3],
    pub parent_radius: f32,
    /// How far this meshlet's surface is from the source surface, and the
    /// source surface from it, at the worst point found by sampling both,
    /// with a quarter added as margin; in world units. 0 for source
    /// triangles.
    pub error: f32,
    /// The same for the meshlets that replace this one at the next level;
    /// never less than `error`. `+∞` when nothing replaces it.
    pub parent_error: f32,
    /// Where this meshlet's vertices start in [`MeshletMesh::vertices`] (and
    /// `positions`, and `attributes` after multiplying by the stride).
    pub vertex_offset: u32,
    /// Where this meshlet's micro-indices start in
    /// [`MeshletMesh::micro_indices`], in bytes.
    pub triangle_offset: u32,
    pub vertex_count: u32,
    pub triangle_count: u32,
    /// The group that produced this meshlet, or `u32::MAX` for source
    /// triangles. Meshlets with the same value here cover the same patch of
    /// surface between them and are drawn or not drawn together.
    pub group: u32,
    /// The group that consumed this meshlet, or `u32::MAX`.
    pub parent_group: u32,
}

impl Meshlet {
    /// The record as 28 words, floats by their bits.
    pub fn to_words(&self) -> [u32; MESHLET_WORDS] {
        let mut w = [0u32; MESHLET_WORDS];
        let mut at = 0;
        let mut put = |v: u32| {
            w[at] = v;
            at += 1;
        };
        for group in [
            (self.center, self.radius.to_bits()),
            (self.cone_axis, self.cone_cutoff.to_bits()),
            (self.cone_apex, self.lod),
            (self.lod_center, self.lod_radius.to_bits()),
            (self.parent_center, self.parent_radius.to_bits()),
        ] {
            for v in group.0 {
                put(v.to_bits());
            }
            put(group.1);
        }
        for v in [
            self.error.to_bits(),
            self.parent_error.to_bits(),
            self.vertex_offset,
            self.triangle_offset,
            self.vertex_count,
            self.triangle_count,
            self.group,
            self.parent_group,
        ] {
            put(v);
        }
        w
    }

    /// The inverse of [`to_words`](Self::to_words).
    pub fn from_words(w: &[u32; MESHLET_WORDS]) -> Self {
        let v3 = |i: usize| {
            [
                f32::from_bits(w[i]),
                f32::from_bits(w[i + 1]),
                f32::from_bits(w[i + 2]),
            ]
        };
        Self {
            center: v3(0),
            radius: f32::from_bits(w[3]),
            cone_axis: v3(4),
            cone_cutoff: f32::from_bits(w[7]),
            cone_apex: v3(8),
            lod: w[11],
            lod_center: v3(12),
            lod_radius: f32::from_bits(w[15]),
            parent_center: v3(16),
            parent_radius: f32::from_bits(w[19]),
            error: f32::from_bits(w[20]),
            parent_error: f32::from_bits(w[21]),
            vertex_offset: w[22],
            triangle_offset: w[23],
            vertex_count: w[24],
            triangle_count: w[25],
            group: w[26],
            parent_group: w[27],
        }
    }

    /// The culling sphere.
    pub fn bounding_sphere(&self) -> Sphere {
        Sphere::new(
            Vector3::new(self.center[0], self.center[1], self.center[2]),
            self.radius,
        )
    }

    /// This meshlet's own error and the sphere it is projected through.
    pub fn lod_bounds(&self) -> LodBounds {
        LodBounds {
            center: self.lod_center,
            radius: self.lod_radius,
            error: self.error,
        }
    }

    /// The error and sphere of what replaces this meshlet one level up.
    pub fn parent_lod_bounds(&self) -> LodBounds {
        LodBounds {
            center: self.parent_center,
            radius: self.parent_radius,
            error: self.parent_error,
        }
    }
}

/// What a build did, in counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuildStats {
    /// Source triangles that went into level 0.
    pub source_triangles: usize,
    /// Source triangles left out because two of their corners were at the
    /// same position: they have no area and cover nothing.
    pub degenerate_triangles: usize,
    /// Meshlets at level 0.
    pub leaf_meshlets: usize,
    /// Meshlets nothing replaces. One, when the whole mesh could be brought
    /// down to a single meshlet; more when it is in pieces that cannot be
    /// merged or when simplification could go no further.
    pub root_meshlets: usize,
    /// Groups that were simplified.
    pub groups: usize,
    /// One more than the highest `lod` of any meshlet.
    pub levels: u32,
}

/// A mesh as meshlets at every level of detail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshletMesh {
    /// Every meshlet of every level, level 0 first.
    pub meshlets: Vec<Meshlet>,
    /// For each meshlet vertex, the index of the source vertex it is.
    pub vertices: Vec<u32>,
    /// The position of each meshlet vertex: `positions[i]` is the source
    /// position of `vertices[i]`, laid out so a meshlet's vertices are
    /// contiguous.
    pub positions: Vec<[f32; 3]>,
    /// The attributes of each meshlet vertex, `attribute_stride` floats
    /// apiece, copied from the source; empty when none were given.
    pub attributes: Vec<f32>,
    pub attribute_stride: usize,
    /// Three bytes per triangle, each an index into its meshlet's vertices.
    pub micro_indices: Vec<u8>,
    pub stats: BuildStats,
}

impl MeshletMesh {
    /// The vertices of meshlet `i`, as source vertex indices. Empty when
    /// there is no such meshlet.
    pub fn meshlet_vertices(&self, i: usize) -> &[u32] {
        let Some(m) = self.meshlets.get(i) else {
            return &[];
        };
        // Checked: the record may have been filled in by a caller, and on a
        // 32-bit target two u32s can add up past a usize.
        let start = m.vertex_offset as usize;
        let Some(end) = start.checked_add(m.vertex_count as usize) else {
            return &[];
        };
        self.vertices.get(start..end).unwrap_or(&[])
    }

    /// The micro-indices of meshlet `i`: three per triangle.
    pub fn meshlet_micro_indices(&self, i: usize) -> &[u8] {
        let Some(m) = self.meshlets.get(i) else {
            return &[];
        };
        let start = m.triangle_offset as usize;
        let end = (m.triangle_count as usize)
            .checked_mul(3)
            .and_then(|n| start.checked_add(n));
        let Some(end) = end else { return &[] };
        self.micro_indices.get(start..end).unwrap_or(&[])
    }

    /// The triangles of meshlet `i`, as source vertex indices.
    pub fn meshlet_triangles(&self, i: usize) -> impl Iterator<Item = [u32; 3]> + '_ {
        let vertices = self.meshlet_vertices(i);
        self.meshlet_micro_indices(i)
            .as_chunks::<3>()
            .0
            .iter()
            .filter_map(move |t| {
                Some([
                    *vertices.get(t[0] as usize)?,
                    *vertices.get(t[1] as usize)?,
                    *vertices.get(t[2] as usize)?,
                ])
            })
    }

    /// An ordinary index buffer into the source vertices for a set of
    /// meshlets — what [`select`](Self::select) returns, say — for drawing
    /// a cut without a meshlet pipeline, or for checking one.
    pub fn indices(&self, meshlets: &[u32]) -> Vec<u32> {
        let mut out = Vec::new();
        for &m in meshlets {
            for t in self.meshlet_triangles(m as usize) {
                out.extend_from_slice(&t);
            }
        }
        out
    }

    /// Every meshlet record end to end, [`MESHLET_WORDS`] words each.
    pub fn meshlet_words(&self) -> Vec<u32> {
        self.meshlets.iter().flat_map(|m| m.to_words()).collect()
    }

    /// [`meshlet_words`](Self::meshlet_words) as little-endian bytes, ready
    /// for a buffer upload.
    pub fn meshlet_bytes(&self) -> Vec<u8> {
        self.meshlets
            .iter()
            .flat_map(|m| m.to_words())
            .flat_map(u32::to_le_bytes)
            .collect()
    }

    /// The micro-indices packed four to a little-endian word and padded with
    /// zeros to a whole word, for storage buffers that cannot hold bytes.
    /// Byte `b` is `(words[b / 4] >> (8 * (b % 4))) & 0xff`.
    pub fn micro_index_words(&self) -> Vec<u32> {
        self.micro_indices
            .chunks(4)
            .map(|c| {
                let mut b = [0u8; 4];
                b[..c.len()].copy_from_slice(c);
                u32::from_le_bytes(b)
            })
            .collect()
    }
}
