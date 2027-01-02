//! A B-rep as triangles, each face with its own vertices.

use super::brep::RhinoBrep;
use super::RhinoError;
use crate::brep::patch;
use crate::core::{BufferAttribute, BufferGeometry};

impl RhinoBrep {
    /// The whole as triangles within `tolerance`, with the surfaces' own
    /// normals. Every face has its own vertices; along an edge they are in
    /// the same places as its neighbour's, so that nothing shows between.
    pub fn mesh(&self, tolerance: f64) -> Result<BufferGeometry, RhinoError> {
        let (mut p, mut n, mut index) = (Vec::new(), Vec::new(), Vec::new());
        // Where chords of a thin face's edges cross, shorter ones may not.
        for (i, finer) in [1.0, 0.2, 0.04].into_iter().enumerate() {
            (p, n, index) = (Vec::new(), Vec::new(), Vec::new());
            let (vertices, parts) = self.parts(tolerance * finer)?;
            let mut whole = true;
            for part in &parts {
                let s = &part.laid.surface;
                let done = patch::fill(s, part.rings(), |v| vertices[v], tolerance, i == 2);
                whole &= done.whole;
                let first = (p.len() / 3) as u32;
                let sign = if part.flipped { -1.0 } else { 1.0 };
                for q in &done.points {
                    p.extend(q.at.map(|c| c as f32));
                    n.extend(q.normal.map(|c| (c * sign) as f32));
                }
                for t in &done.tris {
                    let [a, b, c] = t.map(|i| first + i as u32);
                    index.extend(if part.flipped { [a, c, b] } else { [a, b, c] });
                }
            }
            if whole {
                break;
            }
        }
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(p, 3));
        g.set_attribute("normal", BufferAttribute::new(n, 3));
        g.set_index(index);
        Ok(g)
    }
}
