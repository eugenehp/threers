//! A mesh that follows a surface.

use super::{fail, places, unit, with_places, DeformError};
use crate::brush::Surface;
use crate::core::BufferGeometry;
use crate::math::Vector3;

/// Where one vertex is against the surface: a place on a triangle, and how
/// far off it, in the triangle's own frame.
#[derive(Debug, Clone, Copy)]
struct Hold {
    triangle: usize,
    shares: [f32; 3],
    /// Along the triangle's first edge, out of it, and across, each as a
    /// share of the triangle's size, so a surface that grows carries the
    /// mesh further off.
    off: Vector3,
}

/// A mesh bound to a surface, to follow it as it deforms.
#[derive(Debug, Clone)]
pub struct Wrap {
    holds: Vec<Hold>,
    /// The surface's vertices, by triangle, as bound.
    corners: Vec<[u32; 3]>,
    vertices: usize,
}

/// A triangle's frame and its size: the root of twice its area.
fn frame(a: Vector3, b: Vector3, c: Vector3) -> Option<([Vector3; 3], f32)> {
    let n = (b - a).cross(c - a);
    let size = n.length().sqrt();
    let n = unit(n)?;
    let along = unit(b - a)?;
    Some(([along, n, n.cross(along)], size))
}

impl Wrap {
    /// Binds `mesh` to `surface`, both as they are now: each vertex of the
    /// mesh to the nearest place on the surface.
    pub fn bind(surface: &BufferGeometry, mesh: &BufferGeometry) -> Result<Wrap, DeformError> {
        let on = Surface::new(surface).map_err(|e| DeformError(e.0))?;
        let at = places(surface)?;
        let corners: Vec<[u32; 3]> = (0..surface.triangle_count())
            .map(|t| surface.triangle(t))
            .collect();
        let mut holds = Vec::new();
        for p in places(mesh)? {
            let touch = on.nearest(p);
            let [a, b, c] = corners[touch.triangle].map(|i| at[i as usize]);
            let Some((f, size)) = frame(a, b, c) else {
                return fail("the surface has a triangle with no size where the mesh is nearest");
            };
            let d = p - touch.at;
            holds.push(Hold {
                triangle: touch.triangle,
                shares: touch.shares,
                off: Vector3::new(d.dot(f[0]), d.dot(f[1]), d.dot(f[2])) * (1.0 / size),
            });
        }
        Ok(Wrap {
            holds,
            corners,
            vertices: at.len(),
        })
    }

    /// `mesh` carried by the surface as it is now. `surface` is the one
    /// bound, its vertices moved; `mesh` the one bound, whose other
    /// attributes and triangles are kept.
    pub fn apply(
        &self,
        surface: &BufferGeometry,
        mesh: &BufferGeometry,
    ) -> Result<BufferGeometry, DeformError> {
        Ok(with_places(mesh, &self.points(surface)?))
    }

    /// Where the bound mesh's vertices are on the surface as it is now.
    pub fn points(&self, surface: &BufferGeometry) -> Result<Vec<Vector3>, DeformError> {
        let at = places(surface)?;
        if at.len() != self.vertices {
            return fail(format!(
                "the surface has {} vertices, and the one bound had {}",
                at.len(),
                self.vertices
            ));
        }
        let out = (self.holds.iter())
            .map(|h| {
                let [a, b, c] = self.corners[h.triangle].map(|i| at[i as usize]);
                let on = a * h.shares[0] + b * h.shares[1] + c * h.shares[2];
                match frame(a, b, c) {
                    Some((f, size)) => {
                        on + (f[0] * h.off.x + f[1] * h.off.y + f[2] * h.off.z) * size
                    }
                    None => on,
                }
            })
            .collect();
        Ok(out)
    }
}
