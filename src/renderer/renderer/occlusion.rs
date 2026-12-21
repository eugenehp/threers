//! Occlusion culling (`Renderer::set_occlusion_culling`): what a mesh needs to
//! be drawn as an occluder, or tested against them, on the CPU.

use super::*;
use crate::math::Box3;

/// The small depth image the occluders are drawn into, and how many of them.
pub(super) const WIDTH: u32 = 256;
pub(super) const HEIGHT: u32 = 144;
pub(super) const MAX_OCCLUDERS: usize = 32;
/// Meshes with more triangles than this cost more to draw on the CPU than they
/// are likely to hide. A wall, a building or a rock's proxy has far fewer.
const MAX_TRIANGLES: usize = 1024;
/// How large an occluder has to look: its radius over its distance.
pub(super) const MIN_SIZE: f32 = 0.05;

/// A geometry as occlusion culling sees it.
pub(super) struct OcclusionShape {
    /// Its bounding box. `None` when the vertices are not where the arrays say.
    pub bounds: Option<Box3>,
    /// Positions and triangles, when there are few enough to hide others.
    pub occluder: Option<(Vec<Vector3>, Vec<u32>)>,
}

impl OcclusionShape {
    pub fn of(geom: &BufferGeometry) -> Self {
        let mut shape = Self {
            bounds: None,
            occluder: None,
        };
        // A compute pass moves these, so the arrays say nothing about them.
        if geom.gpu_writable {
            return shape;
        }
        let Some(positions) = geom.positions() else {
            return shape;
        };
        let count = geom.draw_count();
        if count / 3 <= MAX_TRIANGLES && count.is_multiple_of(3) {
            let positions: Vec<Vector3> = positions.collect();
            let indices = match &geom.index {
                Some(index) => index.clone(),
                None => (0..positions.len() as u32).collect(),
            };
            shape.bounds = bounds(positions.iter().copied());
            shape.occluder = Some((positions, indices));
        } else {
            shape.bounds = bounds(positions);
        }
        shape
    }
}

fn bounds(positions: impl Iterator<Item = Vector3>) -> Option<Box3> {
    let mut min = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut max = -min;
    for p in positions {
        // A vertex that is nowhere cannot be bounded.
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return None;
        }
        min = Vector3::new(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
        max = Vector3::new(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
    }
    (min.x <= max.x).then(|| Box3::new(min, max))
}
