//! A handful of triangles, renumbered from zero.
//!
//! Every step of the build works on a few hundred triangles at a time — one
//! group of meshlets — out of a mesh that may have millions of vertices.
//! Scratch arrays sized by the whole mesh would make each such step cost as
//! much as the mesh is large, so each step first renumbers what it touches:
//! its wedges and its position ids become `0..n`, in the order of their
//! global ids, which keeps the renumbering deterministic.

use crate::v3::{from_f32, P3};

pub(crate) struct LocalMesh {
    /// Local wedge → the caller's vertex index.
    pub wedges: Vec<u32>,
    /// Local position → global position id.
    pub pos_global: Vec<u32>,
    /// Triangles by local wedge and by local position, corner for corner.
    pub tw: Vec<[u32; 3]>,
    pub tp: Vec<[u32; 3]>,
    /// Coordinates of each local position.
    pub pos: Vec<P3>,
}

impl LocalMesh {
    /// Renumbers `tris` (by global vertex index). `pos_of` gives each
    /// vertex's position id and `positions` its coordinates.
    pub fn new(tris: &[[u32; 3]], pos_of: &[u32], positions: &[[f32; 3]]) -> Self {
        let mut wedges: Vec<u32> = tris.iter().flatten().copied().collect();
        wedges.sort_unstable();
        wedges.dedup();
        let mut pos_global: Vec<u32> = wedges.iter().map(|&w| pos_of[w as usize]).collect();
        pos_global.sort_unstable();
        pos_global.dedup();
        let mut pos = vec![[0.0; 3]; pos_global.len()];
        // Sorted and deduplicated just above, and every lookup below is for
        // a value that went into the list, so the searches cannot miss.
        let find = |list: &[u32], v: u32| list.binary_search(&v).unwrap_or(0) as u32;
        let mut wedge_pos = Vec::with_capacity(wedges.len());
        for &w in &wedges {
            let lp = find(&pos_global, pos_of[w as usize]);
            pos[lp as usize] = from_f32(positions[w as usize]);
            wedge_pos.push(lp);
        }
        let tw: Vec<[u32; 3]> = tris.iter().map(|t| t.map(|w| find(&wedges, w))).collect();
        let tp = tw
            .iter()
            .map(|t| t.map(|w| wedge_pos[w as usize]))
            .collect();
        Self {
            wedges,
            pos_global,
            tw,
            tp,
            pos,
        }
    }

    /// A triangle of local wedges, as the caller's vertex indices.
    pub fn global(&self, t: [u32; 3]) -> [u32; 3] {
        t.map(|w| self.wedges[w as usize])
    }

    pub fn corners(&self, t: usize) -> [P3; 3] {
        self.tp[t].map(|p| self.pos[p as usize])
    }
}
